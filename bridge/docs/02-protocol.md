# 02 线协议与 A+B 函数表

## 1. 传输层

`AF_UNIX` + `SOCK_SEQPACKET`，监听路径 `$PREFIX/tmp/bridge.sock`（由 Java 传入）。
同 UID、私有目录 `0700`；`nodev` 挂载选项不影响 socket；`sun_path` 上限 108 字节。

**一条消息 = 一帧**。`SOCK_SEQPACKET` 自带消息边界，所以头 + payload 必须用 `sendmsg` 的 `iovec[2]` **一次发出**；拆成两次 `send` 会变成两帧，接收端按 `FrameHeader::from_bytes` 解析必然失败。超长帧用 `MSG_TRUNC` 丢弃。

## 2. 帧头 20 字节（`#[repr(C)]`，显式小端）

| 偏移 | 字段 | 类型 | 说明 |
|---|---|---|---|
| 0 | `magic` | u16 | `0x4252`（'BR'） |
| 2 | `ver` | u16 | 1 |
| 4 | `len` | u32 | payload 字节数（不含头） |
| 8 | `opcode` | u16 | 见下表 |
| 10 | `sig` | u16 | 签名族 id（1..SIG_COUNT） |
| 12 | `slot` | u32 | 全局 slot |
| 16 | `seq` | u32 | 请求/应答配对 |

payload 上限 4096；`Args` 是 16 字节 4×u32，`Caps` 是 16 字节，`REGISTERED` 应答 5 字节。

## 3. opcode

| 值 | 名称 | 方向 | payload | 应答 |
|---|---|---|---|---|
| `0x0100` | `CALL_EXT` | C++→Rust | `Args` (16B) | 仅当 `Sig` 带返回值时回 `REPLY` |
| `0x0101` | `OP_BATCH` | C++→Rust | N × 24B 调用项 | 无（原子执行完再 present） |
| `0xFF00` | `GET_CAPS` | C++→Rust | 空 | `CAPS` |
| `0xFF01` | `CAPS` | Rust→C++ | `Caps` (16B) | — |
| `0xFF02` | `QUERY_EXTENSIONS` | C++→Rust | 空 | `EXTENSIONS` |
| `0xFF03` | `EXTENSIONS` | Rust→C++ | `glGetString(GL_EXTENSIONS)` 串（无 NUL 亦可） | — |
| `0xFF04` | `REGISTER_EXT` | C++→Rust | `[2B sig 小端][NUL 结尾函数名]` | `REGISTERED` |
| `0xFF05` | `REGISTERED` | Rust→C++ | `ok:u8 + slot:u32` | — |
| `0xFF06` | `REPLY` | Rust→C++ | 返回值（u32 或 u64 指针位） | — |

应答帧回显请求的 `seq` 与 `sig`，`slot` 回显；`CALL_EXT` 的应答 `slot` 即被调用的 slot。

## 4. 签名族（9 族，`SIG_COUNT=9`）

| id | 族 | C 签名 | 例子 |
|---|---|---|---|
| 1 | `V_U32` | `void(u32)` | `glClear`、`glActiveTexture` |
| 2 | `V_U32_U32` | `void(u32,u32)` | `glBindTexture` |
| 3 | `V_U32_I32` | `void(u32,i32)` | `glUniform1i` |
| 4 | `V_I32_I32_I32` | `void(i32,i32,i32)` | `glDrawArrays` |
| 5 | `R_U32_V` | `u32()` | `glGetError` |
| 6 | `PTR_U32_U32` | `void*(u32,u32)` | `glMapBufferOES` |
| 7 | `V_F32_F32_F32_F32` | `void(f32,f32,f32,f32)` | `glClearColor` |
| 8 | `V_U32_U32_I32_I32_U32_U32` | 预留 | `glDrawElements` 家族（需扩 Args） |
| 9 | `V_I32_I32_I32_I32` | `void(i32,i32,i32,i32)` | `glViewport` |

`Args.a[]` 编码约定：整数直接按位（i32 用补码，Rust 侧 `as i32`）；f32 用 `f32::from_bits` / `std::memcpy` 到位模式；指针返回值走 `REPLY` 的 u64。

**签名族是硬约束**：`transmute` 到错误签名是 UB，不报错只随机崩。族不够就加新族，同步 `SIG_COUNT`、生成脚本、`Sig::from_u16` 范围。

## 5. A+B：一张全局 slot 表

```
slot ┌── 静态段 [0, GL_STATIC_BASE=15) ──┬── 动态段 [15, ...) ──────────┐
     │ GL_TABLE 编译期常量顺序            │ REGISTER_EXT 运行时追加       │
     │ build_api 启动时批量解析           │ 按设备 GL_EXTENSIONS 挂载     │
     └───────────────────────────────────┴──────────────────────────────┘
        ▲ GlApi.tables[SIG_COUNT][全局 slot]，所有族等长且同步增长 ▲
                 dispatch 只看 (sig, slot)，不区分来源
```

- `RawFn = unsafe extern "C" fn()` 只是**不透明句柄**，从不以这个签名调用；调用前按 `sig` transmute 成真签名。
- 静态段：`vec![None; GL_TABLE.len()]` 逐槽填；**解析失败保持 None 占位，绝不跳过**，否则后面所有 slot 偏移。
- 动态段：分配时**所有族同步 `push(None)`**，只给目标族填 `Some`；上限 256；按 `(sig, name)` 幂等去重。
- `CALL_EXT` 与 `gl_api::call` 对 A/B 完全一致——这是合并的全部红利。

### `GL_TABLE_REV` 漂移检测

`tools/gen_gl_table.py` 用 `sha256(所有 GL_TABLE 项 + 所有 Sig 变项)` 前 4 字节（little）算出一个 u32，写进 5 个生成物：`cpp/include/gl_table.h`、`cpp/include/tgb/glsig.h`、`cpp/include/gl_table_meta.h`、`rust/bridge/src/gl_table_rev.rs`、`rust/bridge/src/gl_slots.rs`。`GET_CAPS` 时客户端比对 `caps.table_rev != GL_TABLE_REV` 就立刻停下。改 `GL_TABLE` 或 `Sig` 后**必须重跑脚本**，并保证 `libbridge.so` 与 `libtgb_client.so` 同步更新。

## 6. 握手与重连时序

```
C++ connect
  → GET_CAPS(空)
  ← CAPS(static_base=15, table_rev=0x6EE765C3, gl_version, dyn_count)
  ★ 校验 table_rev / static_base，不符立即退出
  → 静态段立即可用：CALL_EXT(V_F32..., SLOT_CLEAR_COLOR, ...)
  → QUERY_EXTENSIONS ← EXTENSIONS（按串决定注册什么）
  → REGISTER_EXT(V_U32, "glBindVertexArrayOES")
  ← REGISTERED(ok=1, slot=15)
  → CALL_EXT(V_U32, 15, ...)
  → (可选) tgb_batch_begin / ... / submit 发 OP_BATCH

C++ 重启 / 重连
  → GET_CAPS 再校验一次
  → REGISTER_EXT 同名同 sig → 幂等回已有 slot（桥侧 ExtRegistry 常驻）
  → 无需重放注册，动态 slot 不失效
```

## 7. 三种「加能力」的做法

| 动作 | 步骤 | 协议改动 |
|---|---|---|
| **加静态 opcode（A）** | `gl_api.rs` 的 `GL_TABLE` 加一行 → 重跑 `gen_gl_table.py` → C++ 重编 | 无 |
| **动态注册扩展（B）** | C++ 端 `register_ext(sig, "glXxxOES")` → 拿 slot → `call_ext` | 无 |
| **把高频扩展「毕业」到静态段** | 从 B 试验田移进 `GL_TABLE`，升级 `GL_TABLE_REV` | 无 |

`Resolver::resolve` 的回退顺序：无后缀 → `OES` → `EXT` → `ARB`（gfxstream 的 `LOAD_GLES_FUNCTION_POINTER` 同款）。所以 `GL_TABLE` 里写「无后缀」名字即可同时覆盖 ES3 核心与 ES2 扩展。

## 8. 与 VirGL vtest 协议的区别（供对照）

vtest 是 2-dword 头（`length` + `cmd id`）、32 位 host 字节序、含 `Handshake`/`GetCapset`/`SubmitCmd`/`CreateResource` 等，为兼容 Mesa 的 virgl gallium 后端。本协议只有 20 字节头 + 9 个 opcode，不序列化 GL 命令流，只传「调用哪个函数 + 4 个参数」——因为两端都是你自己的代码，不需要骗过 Mesa。

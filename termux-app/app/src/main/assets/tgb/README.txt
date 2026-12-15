Termux GL Bridge 客户端 SDK（随 APK 内置，由 TgbClientInstaller 自动安装）。
安装后：
  $PREFIX/bin/{tgbcall,example}     命令行工具与示例
  $PREFIX/lib/libtgb_client.so      客户端库
  $PREFIX/include/tgb/*.h           头文件
  $PREFIX/lib/pkgconfig/tgb.pc      pkg-config

运行示例：
  export BRIDGE_SOCKET=$PREFIX/tmp/bridge.sock
  example

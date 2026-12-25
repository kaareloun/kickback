# Kickback

A fast 2D team shooter on a map you can break. Take and hold five outposts across one of eight battlefields, heal and rearm at the ones your team holds, and blow holes through walls on the way.

[![Watch the Kickback trailer](https://kickback.kaarel.dev/reel.jpg)](https://kickback.kaarel.dev/reel.mp4)

[Play in the browser](https://kickback.kaarel.dev/play/) or [download it](https://github.com/kaareloun/kickback/releases/latest) for Linux, Windows or macOS.

## Run it from source

```sh
cargo run --release -p kickback-server
KICKBACK_SERVER=ws://localhost:7777/ws cargo run --release -p kickback
```

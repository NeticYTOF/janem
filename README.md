# janem

Janem is a discord tui which was made bcz discord app is trash rn and it takes so much ram looks bad and for me is unusable and i hate it so i made a tui for the same it does eveyrhting that discord does (almost) and it works and looks so damn good trust me it looks so damn peak opus 5.6 really cooked man anyways i spent way yyyyy to much time on ts bcz i wanted to save my claude usage so lets approve this project so i can buy more claude :thumbsup:
```
cargo build --release
```

that drops janem.exe in target/release. voice is behind a flag because it needs the opus codec, which is the one piece that builds native code:

```
cargo build --release --features audio
```

That compiles opus from source using the same toolchain in around 20 seconds and provides the encryption that Discord requires on every call. You can add video, as in --features audio,video, to share a screen and see cameras. A build without that flag will simply say voice is missing rather than fail to link.

```
cargo test --workspace
```

runs the suite. janem probe runs the backend with absolutely no interface at all and just prints out the event stream (that's how the gateway is tested without a terminal).
janem quite good right ik this name  is random asf i was in a hurry i was naming 3projects at once all cursed names janem joney and oblak :skulk:

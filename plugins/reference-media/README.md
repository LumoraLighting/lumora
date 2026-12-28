# Reference media — Step 15

Install and enable `plugin reference-media on`, then add **Reference media** on the canvas. This is a sandboxed browser part with Look rights only and no lighting or network output.

- Select your own local media files. Up to eight tracks total and one visible reference video, 512 MiB per file. Each clip has an offset in seconds, volume and mute. Play/Pause/Stop, seek and 0.25–2× speed share one local monotonic transport.
- Small audio tracks (≤32 MiB and ≤5 min) receive a bounded approximate waveform if the browser can decode them. Video and audio use browser-supported codecs and the browser's default audio device.
- Choose **Follow Lumora timeline** and press Follow to synchronize read-only with a playing or paused timeline. The desk exposes its exact frame and rational elapsed seconds (including drop-frame), rather than trying to parse displayed timecode. Use per-clip offsets to align e.g. a one-hour timecode start. On missing/stopped timeline, timecode waiting or stale playing transport, pause locally; Detach returns to independent paused transport.
- Audio/video is never uploaded, fetched or stored in the show. File handles, playback and track setup are local to this open part. Removing a part or reloading it requires reselecting files. Browser scheduling and decoding are best effort; this is not a sample-accurate show audio playback engine, hardware audio routing or synchronized playback between computers.
- No timeline commands or cue stores are sent by this part. External media providers, persisted reference clips/OTIO, FFT/transients, capture, annotations and node/video-to-pixel input remain separate future work.

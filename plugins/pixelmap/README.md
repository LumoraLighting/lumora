# Pixel mapping — Step 15 reference plugin

Install the plugin folder (or ZIP containing it, via Lumora's Plugins menu) and turn it on with `plugin pixelmap on`. Add **Pixel mapping** from the canvas's Plugins group. CPU requires only Python 3.9+ (optional GPU setup below); the engine connection is loopback, uses the plugin's granted Values right and never sends DMX itself.

## Pixel nodes

Apply a CPU mapping first. Open Pixel nodes, choose New or an existing node
layer, then add boxes. Drag the title to move a box and choose input IDs
from its menus. Edit parameters in the JSON below the graph. The last row
is the output. For a colour blend add two colours, gradient, wave and mix.
Choose the two colours and wave for the mix inputs. The preview uses local
time and full unset variables. Apply writes the same nodes array to the
mapping and disarms output. Box positions are local to the editor.
There are at most 32 nodes per layer and no cycles. The CPU workers use
the same time, tempo and effect variable levels as the host.

## NatNet tracking

Choose NatNet 3.1 in the part and match that bitstream in Motive. The data
packet does not advertise a version. Other configured versions and layouts
are rejected. Stream rigid bodies only. Disable marker sets, unlabelled and
labelled markers, skeletons, force plates and devices. Bind decimal IDs
0–65535. Enter the local interface and sender IPv4, port (usually 1511)
and multicast group or blank for unicast. Invalid or untracked bodies do
not renew the lease. See [OptiTrack documentation](https://docs.optitrack.com/v3.1/developer-tools/natnet-sdk/natnet-4.0).
Only synthetic packets tested. No vendor library or sample code is included.

## OSC tracking

Choose OSC under External position tracking. Set the local IPv4 interface,
permitted sender and unicast port. A pattern such as `/tracker/{id}/xyz`
matches one marker ID. Send a single OSC message per marker with three
float, double or integer coordinates in metres. All selected markers must
arrive within 200 ms. Bundles are ignored. Tracking transform, expiry and
rearming are shared with PSN. Tested with synthetic messages only.

## Moving zones and scenery

With CPU rendering, use Moving zones and scenery to set a layer's ball radius
or box half-sizes and an inward soft edge, in metres. Layer numbers start at 1.
Use a placed fixture ID for a desk target or bind a tracker alias with
`"tracking":{"spot":"201"}`. Set zones, room, on_loss and fade_seconds inside tracking_transform. The room defaults to a metre cube. For a larger
space set e.g. `"room":{"origin":[-5,-5,0],"span":10}`.
For a two-pixel strip on scenery set
`"scenery":{"target":"cart","heading":"front","offsets":[[0,0,0],[1,0,0]]}`
beside its targets. Bind both points. The vector from cart to front turns
the local X axis about Z. Avoid coincident heading points.
Apply, start the relevant receiver or desk placement feed, then arm.
On external tracker expiry the mapping releases by default. Choose hold
for the last pose or fade for a fade to black before release
(`"fade_seconds":1` by default). Explicit stop releases immediately.
Tests use simulated movement only.

## Mapping

Choose an RGB fixture from the patch catalogue, use Cell 0 for its whole-fixture RGB or select a consecutive range of independently addressed RGB cells, and add a strip/grid. Adjust the JSON and press **Validate & apply mapping**. The mapped positions are normalized XYZ coordinates, independent of DMX addresses. For example, after replacing `stable-led-id` and the optional type name with the identities from your own patch:

```json
{
  "strips": [
    {
      "targets": [{"id":"stable-led-id","first":1,"count":8}],
      "origin":[0,0,0],
      "end":[1,1,0],
      "columns":4,
      "serpentine":true,
      "reverse":false,
      "rotate":0,
      "mirror_x":false,
      "mirror_y":false
    }
  ],
  "types": {"generic-bar-8-rgb":{"gamma":1.8,"max_sum":2.5}},
  "layers": [
    {"kind":"gradient","axis":"x","a":[1,0,0,0],"b":[0,0,1,0]},
    {"kind":"band","axis":"y","a":[0,0,0,1],"width":0.2,"speed":0.25,
     "opacity":0.5,"blend":"max","mask":{"min":[0,0,0],"max":[1,1,1]}}
  ]
}
```

- Targets are stable fixture IDs, **not fixture numbers**. An item without first/count maps the whole RGB fixture. A grid can contain multiple target items in physical order. Reverse reverses this order; serpentine reverses every second row. Rotate is 0/90/180/270; mirrors operate on normalized coordinates. For a line, interpolate depth via the end's Z; the grid never guesses physical cell locations.
- **Add selected placed fixtures** snapshots current whole-fixture RGB positions after the desk's normal placement or MVR import. Stable IDs are stored, and a uniform fit centers the selected bounds in normalized XYZ and preserves proportions. The snapshot is static: re-import/remap after scenery or rig placement changes. For an explicitly tracked alternative, see below. Each selected batch has its own normalization; multi-cell fixtures need explicit cell paths.
- **Draw strip**: choose a fixture/cell range, choose Top (XY), Front (XZ) or Side (YZ), click a polyline in the preview and Finish. Draft depth supplies the third axis; cells are distributed at equal distances along the path. Explicit strips use `points: [[x,y,z],...]` with one point per expanded target, not grid transforms. Gold draft squares do not represent actual output. SVG strip path import accepts one top-level numeric `line` or `polyline` and a numeric `viewBox`, up to 64 KiB/128 vertices; no SVG rendering, transforms, resource references or arbitrary paths. It preserves aspect ratio, inverts SVG Y, and outputs a static sampled strip.
- Colors are R,G,B,W values on 0–1. Layer kinds: solid, gradient along axis, checker (integer scale), moving band (cycles per second, width), and static RGBA raster (nearest-neighbour sample in normalized XY, alpha modulates opacity). Select a local image to add a sampled raster layer; the UI downsamples to at most 24 pixels per side, and the renderer accepts up to 32. Only the small RGBA sample enters the show on explicit Apply, not the original file. The overall 8 KiB setting limit still applies. Opacity and over/add/multiply/max blending; optional 3D rectangular mask. A mask may have `travel:[dx,dy,dz]` (-1…1 per axis) and `period` (0.1…3600 seconds), for deterministic ping-pong translation from its authored bounds. This moves the mask, not the physical fixture. Add text layer creates a small raster from local browser font rendering; no vector text animation. Every frame is deterministic for the supplied elapsed time.
- Direct RGB(_led) or CMY explicitly inverted in the Lumora profile is supported. Uninverted (subtractive) CMY is rejected, as are ambiguous or missing channels. RGB-only targets fold white into RGB. The plugin does **not** touch dimmer, strobe or pan/tilt; existing cue/programmer/master rules still determine actual output. Preview is the rendered color, not a physical photometric prediction.
- `types` is keyed by the actual stable fixture kind shown in the fixture selector. Gamma is an exponent, max_sum is a normalized per-pixel sum limit after gamma (0–4); it is not watts or a safety interlock, and is not an individual fixture override. No power estimate is displayed.
- Maximum 1,024 pixels / 4,096 output keys locally (4,096 / 16,384 in distributed mode), 32 strips, 16 layers and the existing 8 KiB setting budget. A full frame is an atomic Set; messages ≥240 KiB use the engine v40 bounded SetBatch protocol (up to 32,768 combined rows and 2 MiB across records, with a stricter 1,800 KiB pixelmap logical message cap). Long names or multi-emitter targets can still lower the effective capacity. The preview is evenly sampled to at most 512 points (including both endpoints); all mapped output keys are retained. This is a bounded reference renderer, not the million-pixel target.

## Follow placement (fixed world space)

Select placed whole-fixture RGB targets and press **Follow selected placed fixtures**, Apply, then **Start placement tracking**. This creates a strip with `targets` and `follow: {"center":[x,y,z],"span":4}`: center is metres in existing show/MVR coordinates, span is the side of a world-space cube in metres. The initial selection is uniformly fitted (minimum 1 m); edit the center/span before Apply if a larger stage volume is needed. A fixture moving within the cube samples the layers at its new position. Outside the cube its mapped color is black (zero additive levels), not a newly fitted image. A missing placement, wrong target, lost publisher or invalid sample releases **all** plugin-owned output and requires explicit rearming. Fixed strips and followed strips may share one mapping. This follows the desk's authored placement, not pan/tilt, cell orientations or an external motion tracking protocol.

At most 24 whole fixtures with bounded stable IDs across followed strips, one source publisher, ≤4 Hz via the authorized desk part. Coordinates are session-only. The lease reuses the 1.25-second loss rule and strictly increasing sequence, independently of any video lease. Both sources must be ready if both are used. Mapping JSON for any followed strip is limited to 3000 bytes to reserve space for both live payloads in the 8 KiB settings budget. Only fixed world bounds and fixture IDs are persisted. Closing a source part stops its lease; a new publisher cannot automatically rearm.

## External position tracking (local adapter)

For a followed whole fixture, select the fixture in the selector, enter its external marker ID under **External position tracking**, and press **Bind selected fixture**. Apply the mapping. The optional durable `tracking` object maps stable fixture IDs to unique external marker IDs; unbound followed fixtures still follow the desk. A static strip, desk-follow strip, external-follow strip and video layer may share one mapping, within the existing limits. The tracking system must supply the same metre coordinate frame as the authored world cube; no automatic coordinate conversion or fixture aiming.

Choose a local UDP port (default 9462), then explicitly **Start receiver**. Copy the session packet template into a local tracking adapter. Send only complete snapshots to IPv4 `127.0.0.1:PORT` (maximum 4096 bytes per UTF-8 JSON datagram). Example with placeholder session token:

```json
{"token":"SESSION_TOKEN","publisher":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","seq":0,"places":[["marker-201",4,2,6]]}
```

Replace the token with the current template token, choose one random 32-character lowercase hexadecimal publisher ID per sender session, and increment the safe-integer sequence for each fresh snapshot. Marker IDs and order must exactly match the template. The renderer polls at roughly 40 Hz, with bounded receive work; use 10–30 Hz fresh snapshots rather than flooding. Complete new snapshots are required at least every 1.25 seconds. A missing marker, stale owner stream, invalid current-owner snapshot, overload, stop or mapping/rig change releases output and closes the receiver. Start a new receiver and explicitly arm again. Local JSON opens no LAN socket. For PSN directly, use the separate PSN 2.x mode below; NatNet, OSC or other trackers still require a compatible local adapter. No physical tracker has been tested. There is no automatic output and there is no persisted source token, port or sample.

## Send PSN 2.02

Off by default. Start placement tracking, then choose the local IPv4 card,
destination and UDP port under Send desk positions. Map fixture IDs to
decimal marker strings, for example `{"unit":"201"}`. Enable only on the
computer controlling live output. The engine is queried before each send.
Only fresh desk placement rows are eligible. No external tracker feed is
forwarded. Stop sending clears the session command. Verified on loopback only.

## Native PSN 2.x input

External bindings may use numeric PSN tracker IDs (canonical decimal 0–65535). For example `"tracking":{"pixel-one":"201"}`. Choose **PSN 2.x** as protocol, enter the local IPv4 address of the receiving network interface, the exact IPv4 address of the tracking server, and the UDP multicast group/port (PSN defaults **236.10.10.10:56565**). Blank group means explicit unicast to the chosen local interface. Start is always manual and does not send any PSN or DMX packets. For multicast this opens a LAN listener only on request; incoming data is unauthenticated PSN and filtered to the selected sender IP, with one source UDP endpoint pinned per session. Use an isolated show network.

The receiver follows the [PosiStageNet protocol v2.02 description](https://posistage.net/wp-content/uploads/2019/01/PosiStageNetprotocol_v2.02_2016_09_15.pdf) for bounded little-endian data chunks. It reconstructs a complete frame (up to 64 datagrams, each at most 1500 bytes, within 200 ms), handles frame ID wrap and ignores duplicate/old/foreign data. INFO and unknown fields do not provide tracking heartbeats. Position and optional validity only: validity zero/nonfinite/out of 0–1 or absent position makes that marker unavailable. Missing or unavailable bound markers in a complete frame release the plugin output and close the receiver; incomplete/lost frames cannot refresh the existing 1.25 s lease. Server restart with older sequence/time also cannot refresh the existing lease. Fresh start and explicit arm are required after loss. No auto-discovery, velocity extrapolation, orientation, pan/tilt aiming or PSN transmitter. Real multicast and hardware interoperability remain unverified; dry tests use synthetic v2 unicast on loopback.

External position coordinates are metres. The optional saved `tracking_transform` applies to both local JSON and PSN, in the order signed axes then translation. Example `{"axes":[1,-3,2],"offset":[2,0,1]}` chooses input X, negative Z, input Y and adds the offsets (metres). Default identity; no automatic axis convention or calibration guess. Set the transform in the draft and Apply before arming. This moves the mapped pixel sample within the existing fixed world bounds, not the physical fixture.

## Spectra calibration (optional)

A calibrated type uses an offline, fixed linear RGB-to-multi-emitter matrix derived from Lumora's own Spectra solver and local manufacturer/measured SPD data. For example, from the repository root:

```sh
cargo run --locked -p lumora-desk --bin lumora-pixel-calibrate -- \
  /path/to/fixture-kind.json /path/to/spectra-lamp.json > calibration.json
```

The profile filename stem must be the exact patched kind. The exporter checks manufacturer/model/mode, 3–16 additive emitter names, a complete matching cell channel set, and non-estimated, unindexed (uniform) data. It solves the three linear sRGB primary XYZ chromaticities using Spectra's brightest/nearest-gamut solver, then applies a common relative luminance normalization so no sum clips an emitter at full white. It reports whether each primary is reachable. This is a linear, bounded conversion—not a spectral reconstruction of video, a full per-color nonlinear optimizer, or absolute photometric/power calibration.

Select the corresponding fixture in the pixel mapping part and **Load Spectra calibration**, then Apply. The exported `types.<kind>.spectra` matrix is persisted with the mapping. Calibration is explicit and opt-in per kind; no library change silently alters a saved look. Emitter attributes must match every mapped cell with no missing or extra recognized additive channel; UV, dimmer, flags, movement and other non-additive attributes are never controlled through the matrix. The base RGB/RGBW eligibility rule still applies; additional calibrated amber, lime, white and other supported additive emitters are driven only when listed. Inverted CMY is supported when the profile explicitly marks it additive. Raster/video RGB bytes are converted from sRGB to linear for calibrated targets; numeric layer values are linear, and explicit W is folded into the RGB basis. Gamma and normalized output cap are applied per emitter after conversion. Preview shows intended RGB (not a measured appearance), not an emitter-channel readout. A gamut warning is shown when importing a matrix with unreachable primaries. Re-export and explicitly apply if fixture data changes. Physical color accuracy must be checked on the actual rig.

## Local video source

Open **Local video source**, add a video layer (JSON kind `stream`), Apply, choose a local video (≤512 MiB) and Start video sampling. The video is muted and decoded on that browser only. The part sends only ≤16×16 RGBA samples from newly presented frames at ≤4 Hz via live plugin settings; the source is shared by stream layers. No remote URL, camera permission, network video protocol, full video asset, audio or direct DMX. Samples are transient and may be seen by the desk's other authorized users. A streaming mapping has a lower 6000-byte budget, leaving room for its source frame in the 8 KiB setting limit.

A source token is tied to the exact mapping/rig and plugin process, with one active publisher and strictly increasing sequence. It must receive a fresh valid frame before output can be explicitly armed. A cached/replayed frame, competing publisher or stale token cannot keep the lease alive. If frames stop for 1.25 seconds (plus desk/engine communication latency), the source is cleared, the arm token changes and the plugin's entire contribution releases to the underlying mix. A current owner's invalid new frame or explicit stop also releases. A new source never automatically rearms. This is a bounded low-resolution preview/reference source, not a video-server transport or hardware safety interlock.

## Preview and output

Preview is always available without setting light. **Arm mapped output** explicitly enables output for the current plugin process and exact mapping/rig; Release removes only the plugin's owned keys. The token invalidates when mapping or rig identities/attributes change, on release, and on process restart. The session token uses a reserved `_session_` setting that never enters the show file or autosave. Bad/missing/duplicate mappings refuse output; disconnection removes the plugin's contribution. Actual addresses, routing, priority and the programmer remain owned by Lumora. Do not treat plugin arming as a hardware emergency stop.

Tests: `python3 -m unittest discover -s tests -p test_pixelmap.py -v`, `node tools/step15-dry.cjs` after building the desk. Use a disconnected or dry engine during setup.

## Native local media bridge (larger RGBA frames)

The `stream` layers can instead use `"stream_input": "tcp"` at the mapping root. In **Local video source**, choose **Native TCP (256 × 256)**, add a video layer if needed, Apply, and explicitly **Start native receiver** on an available port (default 9463). A source must deliver a complete fresh frame before the operator can explicitly arm output. The browser sampler is ignored in this mode. Stop, invalid authenticated input, disconnect, 1.25 s without a new complete frame, overload, or a mapping/rig change releases the contribution and closes the receiver; a new token and explicit restart/rearm are required. The listener binds only to IPv4 `127.0.0.1`, never the show network. It does not start a media server, decode a video, fetch content or transmit DMX. Do not expose or proxy the port to other hosts.

Use the dependency-free bridge sender from the repository. Copy the native media token displayed in Lumora and enter it at the prompt (or set the local `LUMORA_MEDIA_TOKEN` environment variable). No token, active port or frame is saved with the show. To test with an authored RGB pattern on a **dry** desk:

```sh
python3 tools/pixelmap-send-rgba.py --test-pattern --port 9463 --width 256 --height 144 --fps 25
```

A local producer can pipe tightly packed, top-row-first RGBA8 frames into the same sender (e.g. a user-provided local video decoded by an installed FFmpeg):

```sh
ffmpeg -re -i /path/to/your-local-video -an -vf 'fps=25,scale=256:144' -pix_fmt rgba -f rawvideo pipe:1 | python3 tools/pixelmap-send-rgba.py --port 9463 --width 256 --height 144 --fps 25
```

The bridge accepts up to 256 × 256 pixels per frame, a single authenticated client and a strictly increasing sequence. The example sender paces 1–30 fps. This is a bounded local raw-frame protocol, not native NDI, Spout, Syphon, SDI or full-resolution video decoding. A slower renderer, producer, or overloaded socket can result in skipped intermediate frames or a released source; no frame rate or hardware acceptance is guaranteed. See API.md for the binary wire format. Do not reuse tokens or publish them in logs. The 6000-byte streaming mapping budget remains (3000 with followed positions); native frame bytes bypass plugin settings entirely.

## Optional GPU compositor

The default is CPU; old shows keep their existing deterministic CPU output without new dependencies. To try the GPU path, install `wgpu==0.33.0` explicitly into the Python environment that starts the pixelmap plugin, using Python 3.10+ and a supported WebGPU adapter (Metal, Vulkan or D3D12). Select **GPU (layers + media)** in the mapping editor (or set `"renderer": "gpu"` at the mapping root), then **Validate & apply mapping**. The requested backend is persisted, not the active device or arm. The UI reports the effective backend and fallback reason before you arm. No packages are installed or network services started by the plugin.

A persistent WGSL compute pipeline dispatches RGBW layer composition in groups of 64 pixels. It supports solid, gradient, checker, band, static sampled raster (≤32×32), leased browser video (≤16×16) or native RGBA (≤256×256), translated masks and all four blend modes. CPU calculates fixed/follow geometry and exact mask/checker/band/nearest-texel decisions. Packed RGBA8 raster bytes stay on the GPU; all stream layers share one bounded slot updated only on changed accepted frame bytes, with alpha blending and the linear-sRGB lookup for Spectra targets performed in WGSL. Missing or expired video is never sampled from cached data, and the slot is cleared on loss. The CPU retains gamma, cap, Spectra calibration, channel inversion and 16-bit encoding. GPU continuous arithmetic uses f32 rather than CPU f64, so small output differences are possible. Mappings with gamma below 1 explicitly use CPU because near-black rounding differences can be amplified. Browser decoding/sampling and publisher lease limits are unchanged; the explicitly started native bridge supports larger RGBA frames. This is not full-resolution GPU video decoding.

GPU initialization is deferred until the previous mapping has released its contribution. Missing adapters/dependencies or setup errors select CPU visibly before arm. A render error, nonfinite/out-of-range readback or a 250 ms worker response timeout releases mapped keys and rotates the arm token before CPU can take over. CPU fallback can be explicitly rearmed; applying the mapping retries a healthy worker, but a timed-out worker is retired until plugin restart. Device setup is bounded to a 3 s worker response timeout; a stuck driver is not forcibly killed, and this is not a hardware safety interlock. One worker/device is allocated per plugin process only after GPU is requested.

Measure the complete compute path (including host encoding and readback) without a desk or DMX:

```sh
python3 tools/pixelmap-benchmark.py --frames 120
python3 tools/pixelmap-benchmark.py --gpu --frames 120  # optional wgpu adapter required
python3 tools/pixelmap-benchmark.py --gpu --pixels 1024 --media --frames 120
python3 tools/pixelmap-benchmark.py --gpu --pixels 1024 --media --media-side 256 --frames 120
LUMORA_TEST_GPU=1 python3 -m unittest discover -s tests -p test_pixelmap_gpu.py -v
```

The synthetic benchmark reports median/p95 frame times and maximum difference against CPU; it uses generous test-only worker timeouts and does not qualify live latency. GPU is not inherently faster at this bounded workload; no throughput improvement or real show/hardware compatibility is claimed. CI explicitly tests compute on a software Vulkan adapter and a dry eight-universe synthetic patch; validate performance and output on the intended Mac/Windows/Linux hardware, disconnected from physical rigs, before use.

## Distributed rendering on separate computers

The desk's pixelmap process is the **coordinator**. Select **Distributed (workers)**, apply the mapping, and explicitly pair 2–16 workers. Each worker renders a balanced, contiguous shard of the same XYZ mapping, including procedural/masked layers and sampled RGBA media, at the same frame time. Neither fixture identities, patch addresses nor engine credentials are sent to a render worker. The coordinator retains exact fixture encoding, Spectra matrices, gamma, limits and all authority over a single atomic output transaction. CPU and optional WebGPU workers may be mixed; all workers must be CPU for gamma below 1. No automatic discovery, failover or CPU output fallback.

Copy the pixelmap plugin directory to each render machine, with Python 3.10+ and, for GPU workers, explicitly install `wgpu==0.33.0` and provide a compatible adapter. Generate a TLS certificate and private key **locally on each worker** (keep the key private):

```sh
openssl req -x509 -newkey rsa:2048 -nodes -days 365 -subj '/CN=Lumora render worker' -keyout worker-key.pem -out worker-cert.pem
python3 plugins/pixelmap/render_worker.py --bind 10.10.1.50 --port 9470 --cert worker-cert.pem --key worker-key.pem --renderer cpu
```

Replace the bind address with the actual worker's IPv4 show-network interface. For a dry loopback test use 127.0.0.1 and separate ports. Use `--renderer gpu` only with the optional GPU dependencies. The worker reports its certificate SHA256 fingerprint and a randomly generated pairing token; alternatively provide a 64-lowercase-hex token through `LUMORA_PIXEL_WORKER_TOKEN` without printing it. Transfer both over a trusted out-of-band channel. Do not copy the worker private key to the desk, or put pairing tokens in logs, shell history, saved shows or GitHub. Restart the worker to create a fresh generated token.

In the pixel mapping part, open **Distributed render workers**, enter the numeric IPv4 endpoint, port, pinned fingerprint and secret for each worker, then **Connect workers**. The session-only request is visible to authorized live desk users; use trusted machines and an isolated show network. Workers receive media pixels and positions, so they too must be trusted. TLS verifies the manual certificate pin before any pairing secret is sent. No automatic outbound requests occur until the operator explicitly pairs the endpoints. Once all workers are ready, and any source leases are fresh, **Arm mapped output** separately. The status shows each worker's backend, shard size and frame time. **Disconnect & release** releases the entire mapping and rotates the pairing capability. A missing, late, malformed or disconnected shard likewise releases all owned keys, invalidates the pairing and arm and requires explicit reconnection. While disconnected the local CPU may generate a preview but cannot arm distributed output.

Distributed bounds: up to 4,096 pixels, 16,384 destination keys, 2–16 nonempty shards (at most 1,024 pixels each; four or more for 4,096 pixels), subject to the bounded atomic SetBatch protocol. A complete new frame or release remains one mixer update regardless of how many record lines were sent. The inline mapping is limited to 5,400 bytes (3,800 for a stream layer, 1,000 for followed positions) to leave room in the existing 8 KiB settings budget for session-only worker descriptors and source leases. That room is not enough for 16 workers beside an inline mapping near its limit: keep such a mapping [in its own file](#large-mapping-files). **Connect workers** counts the settings, with the largest video frame, placements and tracker request still to be sent, and for file inputs a command with a 128-character path for each source. If that does not fit, it says how many workers would instead of connecting. Play refuses only what the desk would refuse, and then releases the output. The limit is 4,096 RGBW pixels. The plugin does not send 30 frames a second at that size, nor at 1,024: after the work of each frame it waits 25 ms. See the [frame rates](#frame-rates-of-distributed-mappings). Setup waits at most four seconds and the complete render-shard response has a 250 ms deadline, not a guaranteed frame rate. A worker accepts one authenticated job at a time and closes idle sessions after five seconds. See API.md for the bounded wire protocol. Synthetic loopback separate-process tests exercise exact CPU parity, cached source changes, rejection and full release. Real separate-host latency, physical hardware and show-network throughput still need measurement.

### Frame rates of distributed mappings

Measured on one 4-core 2.1 GHz virtual machine with stand-ins for the engine and the workers that answer at once, a new colour on every pixel in every frame. No real engine, workers, network or lamps: those can only add time.

| RGBW pixels | Time for a frame, median | Frames a second |
|---:|---:|---:|
| 1,024 | 36–38 ms | 26–28 |
| 4,096 (the limit) | 72–77 ms | 13–14 |
| 16,384 (above the limit, measured only) | 247–265 ms | about 4 |

A frame is the work on the computer that runs the show and then the 25 ms wait. Most of the work turns colours into fixture values. 16,384 pixels are more than one atomic frame holds, so that row lifts the limits inside the measurement and encodes four blocks that are never sent. `python3 -O tools/pixelmap-benchmark.py --scale` measures the same on your computer.

Large Set frames require matching v40 engine and desk; previous small frames still use ordinary Set. For larger messages the coordinator preflights every chunk before Begin, sends ordered chunks and commits once. A failed stage closes the connection rather than carrying stale output. The engine allows up to two seconds for assembly, not a display-frame deadline or a promised physical throughput. CPU-only exact separate-process parity tests exercise 4,096 pixels over four workers and reconstruct 16,384-key full frames and releases. Multi-host timing and large engine/physical output still need validation.

### Local files
Install ffmpeg and ffprobe together on PATH or set LUMORA_FFMPEG to the
absolute ffmpeg executable before starting Lumora. Add a video layer, choose
File via ffmpeg and Apply. Enter an absolute local path (MP4, MOV, MKV, WebM,
AVI, MPEG, FLV or Ogg, up to 3840 × 2160). Optionally crop in source pixels
with x,y,width,height. Set the output to the sampling grid you need, up to
1024 × 1024 on CPU or 256 × 256 with GPU or workers. Playback targets 30 fps. A decoder that cannot keep up plays the file more
slowly. If no complete frame arrives for 1.25 seconds during playback, Lumora
stops the decoder and releases the output. Pause holds the current frame.
Choose Loop before Play. Play / Jump restarts at the specified seconds and
requires arming again. Pause holds the picture. Stop, end of file or decoder
loss releases output. Paths and playback commands are session-only.

### Live sources
Choose File or live via ffmpeg, or Named sources for up to four inputs
(127 × 127 each). Apply the mapping first. Use List cameras and select a
device (AVFoundation on macOS, DirectShow on Windows, V4L2 on Linux), or
choose Network and type a plain rtsp://host/path, srt://host:port or
udp://host:port address. Press Play to connect and arm separately.
Do not enter passwords. Credentials, query parameters and fragments are
rejected before launch. The address field is masked. Devices and URLs do
not belong to saved mappings. Live reads replace the previous frame and
do not queue for display. Stop before changing inputs.

### Shared pictures
Install syphon-python==0.2.0 on macOS 12+ with Python 3.10+ or
SpoutGL==0.1.2 on Windows with Python 3.11+ in the plugin Python environment. Apply a file
or named stream layer. Choose Syphon / Spout, List shared pictures, select
the running sender, then Play. Choose up to 256 × 256 (127 × 127 in named
mode). The input must be an 8-bit RGBA or BGRA texture up to 4096 per side.
If a sender publishes no new frame for 1.25 seconds, its picture expires.
Use a sender that publishes continuously, even for a still picture. Stop
and playback errors keep the list. Choose Play again to restart. Listing
again requires a new selection so a reordered list cannot substitute a sender.
Other inputs
work without either package. Tested with simulated senders only.

### [NDI®](https://ndi.video/) reception on desktop computers
NDI® is a registered trademark of Vizrt NDI AB.

Install the vendor runtime separately. Set LUMORA_NDI_LIBRARY to the absolute
path of the installed runtime library. Apply a stream layer, choose the NDI
input and press Find NDI senders to discover for three seconds. Select a
sender and press Play. Only the chosen source is received. Stop releases the
picture. A missing runtime leaves other inputs available. No SDK, runtime or
tools are distributed. See the [vendor terms](https://docs.ndi.video/all/developing-with-ndi/sdk/licensing)
before deployment, especially for fixed-purpose hardware. Only a simulated
runtime has been tested.

### Large mapping files

For mappings beyond the inline limit, set `LUMORA_PIXEL_MEDIA` to the absolute
path of the show's existing media folder before launching Lumora. From a shell
with the same variable, run `python3 plugins/pixelmap/pixelmap.py --store-mapping draft.json`.
Paste the printed JSON reference in the mapping editor, Apply, check the preview
and save the show. The import writes a separate immutable pixelmap-*.json file
(up to 512 KiB). Edit the source and import again for a new revision. Copy the
media folder when moving the show and set the variable on the new machine.
The page's input controls, sources and renderer follow what is in the file. Its draft
tools and the node editor do not edit a file: change the source and import it again.
No path comes from show data. Missing or changed content releases the mapping.
Small mappings continue to work inline without a media folder.

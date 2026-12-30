"""Optional WebGPU compositor. No GPU import or device use on the CPU path.

The host supplies *exact* CPU mask, binary-layer and nearest texel decisions;
the compute shader samples packed RGBA8 and performs RGBW blending. Output encoding stays in
pixelmap.py. All buffers are bounded by the validated mapping.
"""
from __future__ import annotations

from queue import Empty, Queue
import struct
from threading import Thread

if __package__:
    from .media_ingest import MAX_BYTES, MAX_SIDE
else:
    from media_ingest import MAX_BYTES, MAX_SIDE


if __package__:
    from . import shader
else:
    import shader

SHADER = """
struct Point {
    xyz: vec3<f32>, enabled: u32,
    choice_bits: u32, to_linear: u32, sample_base: u32, pad: u32,
}
struct Layer {
    a: vec4<f32>, b: vec4<f32>,
    opacity: f32, kind: u32, axis: u32, blend: u32,
    raster_slot: u32, data_offset: u32, data_size: u32, pad: u32,
}
@group(0) @binding(0) var<storage, read> points: array<Point>;
@group(0) @binding(1) var<storage, read> layers: array<Layer>;
@group(0) @binding(2) var<storage, read_write> output: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> raster_indices: array<u32>;
@group(0) @binding(4) var<storage, read> texels: array<u32>;
fn decode_channel(byte: u32, to_linear: u32) -> f32 {
    if (to_linear != 0u) { return bitcast<f32>(texels[byte]); }
    return f32(byte) / 255.0;
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= arrayLength(&points)) { return; }
    let p = points[id.x];
    var result = vec4<f32>(0.0);
    for (var i = 0u; i < arrayLength(&layers); i++) {
        let bit = 1u << i;
        if ((p.enabled & bit) == 0u) { continue; }
        let l = layers[i];
        var src = l.a;
        var alpha = 1.0;
        if (l.kind == 1u) {
            src = l.a + (l.b - l.a) * p.xyz[l.axis];
        } else if (l.kind == 2u && (p.choice_bits & bit) != 0u) {
            src = l.b;
        } else if (l.kind == 3u) {
            let index = raster_indices[p.sample_base + l.raster_slot];
            // Missing live source uses a sentinel, never previously cached media.
            if (index >= l.data_size) { continue; }
            let rgba = texels[l.data_offset + index];
            src = vec4<f32>(decode_channel(rgba & 255u, p.to_linear),
                            decode_channel((rgba >> 8u) & 255u, p.to_linear),
                            decode_channel((rgba >> 16u) & 255u, p.to_linear), 0.0);
            alpha = f32(rgba >> 24u) / 255.0;
        }
        var blended = src;
        switch l.blend {
            case 1u: { blended = min(result + src, vec4<f32>(1.0)); }
            case 2u: { blended = result * src; }
            case 3u: { blended = max(result, src); }
            default: {}
        }
        result = clamp(result + (blended - result) * l.opacity * alpha,
                       vec4<f32>(0.0), vec4<f32>(1.0));
    }
    output[id.x] = result;
}
"""


class Compositor:
    """Persistent compute pipeline, packed static media and one leased stream."""
    def __init__(self, layers, count):
        import wgpu  # optional, installed explicitly by operator

        self.count = count
        self.device = None
        self.buffers = []
        self.media_count = sum(l.kind in ("raster", "stream") for l in layers)
        self.has_stream = any(l.kind == "stream" for l in layers)
        self.stream_data = None
        try:
            adapter = wgpu.gpu.request_adapter_sync(power_preference="high-performance")
            if adapter is None:
                raise RuntimeError("no adapter")
            self.device = device = adapter.request_device_sync()
            self.custom = [i for i,l in enumerate(layers) if l.kind=="shader"]
            code = shader.program(SHADER,layers) if self.custom else SHADER
            self.pipeline = device.create_compute_pipeline(
                layout="auto", compute={"module": device.create_shader_module(code=code),
                                        "entry_point": "main"})
            usage = wgpu.BufferUsage
            point_buffer = device.create_buffer(size=count * 32, usage=usage.STORAGE | usage.COPY_DST)
            self.buffers.append(point_buffer)
            # First 256 u32 words contain an f32 linear-sRGB lookup table.
            # Static RGBA bytes follow; all stream layers share one reserved
            # bounded native/browser RGBA source, updated only on changed data.
            linear = [v / 255 for v in range(256)]
            data = bytearray(struct.pack("<256f", *(v / 12.92 if v <= .04045 else
                                 ((v + .055) / 1.055) ** 2.4 for v in linear)))
            static_offsets = {}
            for i, layer in enumerate(layers):
                if layer.kind == "raster":
                    static_offsets[i] = len(data) // 4
                    data.extend(layer.raster[2])
            self.stream_offset = len(data)
            if self.has_stream:
                data.extend(bytes(MAX_BYTES))
            packed_layers = []
            slot = 0
            for i, l in enumerate(layers):
                offset, size, raster_slot = 0, 0, 0
                if l.kind == "raster":
                    offset, size = static_offsets[i], len(l.raster[2]) // 4
                elif l.kind == "stream":
                    offset, size = self.stream_offset // 4, MAX_SIDE * MAX_SIDE
                if size:
                    raster_slot = slot
                    slot += 1
                packed_layers.append(struct.pack("<9f7I", *l.a, *l.b, l.opacity,
                    {"solid": 0, "gradient": 1, "checker": 2, "band": 2, "raster": 3, "stream": 3, "shader": 4}[l.kind],
                    l.axis, ("over", "add", "multiply", "max").index(l.blend), raster_slot, offset, size, 0))
            packed = b"".join(packed_layers)
            layer_buffer = device.create_buffer_with_data(data=packed, usage=usage.STORAGE | usage.COPY_DST)
            self.buffers.append(layer_buffer)
            result_buffer = device.create_buffer(size=count * 16, usage=usage.STORAGE | usage.COPY_SRC)
            self.buffers.append(result_buffer)
            sample_buffer = device.create_buffer(size=max(4, count * self.media_count * 4),
                                                 usage=usage.STORAGE | usage.COPY_DST)
            self.buffers.append(sample_buffer)
            texel_buffer = device.create_buffer_with_data(data=data, usage=usage.STORAGE | usage.COPY_DST)
            self.buffers.append(texel_buffer)
            self.bind_group = device.create_bind_group(layout=self.pipeline.get_bind_group_layout(0), entries=[
                {"binding": i, "resource": {"buffer": buffer, "offset": 0, "size": buffer.size}}
                for i, buffer in enumerate(self.buffers)])
            # Warm the dispatch/readback path under the setup timeout, before
            # the session can arm, rather than cold-compiling on a live frame.
            warm_media = [(False, (0xffffffff,) * self.media_count)] * count if self.media_count else None
            if self.compose([((0., 0., 0.), 0, 0)] * count, warm_media) != ((0., 0., 0., 0.),) * count:
                raise RuntimeError("GPU warm-up returned invalid data")
        except Exception:
            self.close()
            raise

    def clock(self,seconds,tempo):
        for i in self.custom:
            self.device.queue.write_buffer(self.buffers[1],64*i+16,struct.pack("<ff",seconds,tempo))

    def compose(self, rows, media_rows=None, source=None):
        if len(rows) != self.count:
            raise ValueError("GPU point count changed")
        device = self.device
        if self.media_count:
            if media_rows is None or len(media_rows) != self.count or any(
                    len(indices) != self.media_count for _, indices in media_rows):
                raise ValueError("GPU media index count changed")
            points = b"".join(struct.pack("<3f5I", *xyz, enabled, choices, int(linear),
                                         i * self.media_count, 0)
                              for i, ((xyz, enabled, choices), (linear, _)) in enumerate(zip(rows, media_rows)))
            indices = [index for _, samples in media_rows for index in samples]
            device.queue.write_buffer(self.buffers[3], 0, struct.pack(f"<{len(indices)}I", *indices))
        else:
            points = b"".join(struct.pack("<3f5I", *xyz, enabled, choices, 0, 0, 0)
                              for xyz, enabled, choices in rows)
        if self.has_stream:
            raw = source[2] if source is not None else None
            if raw != self.stream_data:
                # Clear unused bytes on smaller frames, and clear the whole
                # slot on lease removal. No stale GPU frame may be sampled.
                size = max(len(raw or b""), len(self.stream_data or b""))
                if size > MAX_BYTES:
                    raise ValueError("GPU stream frame exceeds reserved slot")
                padded = (raw or b"").ljust(size, b"\0")
                device.queue.write_buffer(self.buffers[4], self.stream_offset, padded)
                self.stream_data = raw
        device.queue.write_buffer(self.buffers[0], 0, points)
        encoder = device.create_command_encoder()
        compute = encoder.begin_compute_pass()
        compute.set_pipeline(self.pipeline)
        compute.set_bind_group(0, self.bind_group)
        compute.dispatch_workgroups((self.count + 63) // 64)
        compute.end()
        device.queue.submit([encoder.finish()])
        raw = device.queue.read_buffer(self.buffers[2])
        return tuple(struct.iter_unpack("<4f", raw))

    def close(self):
        if self.device is not None:
            self.device.destroy()
            self.device = None


class Worker:
    """One daemon owns the device; a stalled driver cannot block the desk loop.

    A timeout permanently retires the worker for this plugin process; there is
    never a second potentially stalled GPU thread. CPU fallback is explicit in
    the session status and requires a new arm token after a runtime failure.
    """
    def __init__(self, factory=Compositor, setup_timeout=3., frame_timeout=.15):
        self.requests = Queue(maxsize=2)  # one request plus a retirement sentinel
        self.responses = Queue(maxsize=1)
        self.failed = False
        self.setup_timeout = setup_timeout
        self.frame_timeout = frame_timeout
        self.thread = Thread(target=self._run, args=(factory,), daemon=True)
        self.thread.start()

    def _run(self, factory):
        backend = None
        while True:
            op, args = self.requests.get()
            try:
                if op in ("configure", "close"):
                    if backend is not None:
                        old, backend = backend, None
                        old.close()
                    if op == "close":
                        return
                    backend = factory(*args)
                    result = None
                else:
                    result = backend.compose(*args)
                self.responses.put((True, result))
            except Exception as error:
                if op == "close":
                    return
                self.responses.put((False, error))

    def _request(self, op, args, timeout):
        if self.failed:
            raise RuntimeError("GPU worker timed out; restart plugin")
        self.requests.put_nowait((op, args))
        try:
            ok, result = self.responses.get(timeout=timeout)
        except Empty:
            self.failed = True
            # Retire and destroy if the driver eventually returns.
            self.requests.put_nowait(("close", ()))
            raise TimeoutError("GPU worker timed out; restart plugin") from None
        if not ok:
            raise RuntimeError("GPU device unavailable or render failed") from result
        return result

    def configure(self, layers, count):
        self._request("configure", (layers, count), self.setup_timeout)

    def compose(self, rows, *media):
        return self._request("compose", (rows, *media), self.frame_timeout)

    def close(self):
        if not self.failed and self.thread.is_alive():
            self.failed = True
            self.requests.put_nowait(("close", ()))

"""Optional WebGPU compositor. No GPU import or device use on the CPU path.

The host supplies *exact* CPU mask and binary-layer decisions; the compute
shader does continuous sampling and RGBW blending. Output encoding stays in
pixelmap.py. All buffers are bounded by the validated mapping.
"""
from __future__ import annotations

from queue import Empty, Queue
import struct
from threading import Thread


SHADER = """
struct Point {
    xyz: vec3<f32>, enabled: u32,
    choice_bits: u32, pad0: u32, pad1: u32, pad2: u32,
}
struct Layer {
    a: vec4<f32>, b: vec4<f32>,
    opacity: f32, kind: u32, axis: u32, blend: u32,
}
@group(0) @binding(0) var<storage, read> points: array<Point>;
@group(0) @binding(1) var<storage, read> layers: array<Layer>;
@group(0) @binding(2) var<storage, read_write> output: array<vec4<f32>>;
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
        if (l.kind == 1u) {
            src = l.a + (l.b - l.a) * p.xyz[l.axis];
        } else if (l.kind == 2u && (p.choice_bits & bit) != 0u) {
            src = l.b;
        }
        var blended = src;
        switch l.blend {
            case 1u: { blended = min(result + src, vec4<f32>(1.0)); }
            case 2u: { blended = result * src; }
            case 3u: { blended = max(result, src); }
            default: {}
        }
        result = clamp(result + (blended - result) * l.opacity,
                       vec4<f32>(0.0), vec4<f32>(1.0));
    }
    output[id.x] = result;
}
"""


class Compositor:
    """One persistent pipeline and three buffers for one validated plan."""
    def __init__(self, layers, count):
        import wgpu  # optional, installed explicitly by operator

        self.count = count
        self.device = None
        self.buffers = []
        try:
            adapter = wgpu.gpu.request_adapter_sync(power_preference="high-performance")
            if adapter is None:
                raise RuntimeError("no adapter")
            self.device = device = adapter.request_device_sync()
            self.pipeline = device.create_compute_pipeline(
                layout="auto", compute={"module": device.create_shader_module(code=SHADER),
                                        "entry_point": "main"})
            usage = wgpu.BufferUsage
            point_buffer = device.create_buffer(size=count * 32, usage=usage.STORAGE | usage.COPY_DST)
            self.buffers.append(point_buffer)
            packed = b"".join(struct.pack("<9f3I", *l.a, *l.b, l.opacity,
                                          {"solid": 0, "gradient": 1, "checker": 2, "band": 2}[l.kind],
                                          l.axis, ("over", "add", "multiply", "max").index(l.blend))
                              for l in layers)
            layer_buffer = device.create_buffer_with_data(data=packed, usage=usage.STORAGE)
            self.buffers.append(layer_buffer)
            result_buffer = device.create_buffer(size=count * 16, usage=usage.STORAGE | usage.COPY_SRC)
            self.buffers.append(result_buffer)
            self.bind_group = device.create_bind_group(layout=self.pipeline.get_bind_group_layout(0), entries=[
                {"binding": i, "resource": {"buffer": buffer, "offset": 0, "size": buffer.size}}
                for i, buffer in enumerate(self.buffers)])
            # Warm the dispatch/readback path under the setup timeout, before
            # the session can arm, rather than cold-compiling on a live frame.
            if self.compose([((0., 0., 0.), 0, 0)] * count) != ((0., 0., 0., 0.),) * count:
                raise RuntimeError("GPU warm-up returned invalid data")
        except Exception:
            self.close()
            raise

    def compose(self, rows):
        if len(rows) != self.count:
            raise ValueError("GPU point count changed")
        points = b"".join(struct.pack("<3f5I", *xyz, enabled, choices, 0, 0, 0)
                         for xyz, enabled, choices in rows)
        device = self.device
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

    def compose(self, rows):
        return self._request("compose", (rows,), self.frame_timeout)

    def close(self):
        if not self.failed and self.thread.is_alive():
            self.failed = True
            self.requests.put_nowait(("close", ()))

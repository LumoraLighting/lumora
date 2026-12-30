"""A restricted WGSL expression in a fixed function. No statements or resources."""
import multiprocessing
import re


def expression(text):
    if (not isinstance(text,str) or not 1<=len(text)<=768 or
            not re.fullmatch(r"[a-zA-Z0-9_., ()+*/\n\t\-]+",text)
            or any(t in text for t in ("//","/*","*/"))):
        raise ValueError("Use one WGSL colour expression")
    words = set(re.findall(r"[a-zA-Z_][a-zA-Z0-9_]*",text))
    allowed = set("place time tempo values vec2f vec3f vec4f f32 sin cos abs fract mix max min clamp floor ceil smoothstep step length distance dot pow sqrt exp select".split())
    if any(w not in allowed and not re.fullmatch("[xyzwrgbaf]{1,4}",w) for w in words):
        raise ValueError("Unknown WGSL name or unsupported control flow")
    depth = 0
    for ch in text:
        depth += (ch=="(")-(ch==")")
        if not 0<=depth<=24:
            raise ValueError("Check shader parentheses")
    if depth:
        raise ValueError("Check shader parentheses")
    return text


def program(base,layers):
    declarations, calls = [],[]
    for i,layer in enumerate(layers):
        if layer.kind=="shader":
            body = expression(layer.raster)
            declarations.append(f"fn shade{i}(place:vec3f,time:f32,tempo:f32,values:vec4f)->vec4f{{return {body};}}")
            calls.append(f"if (i == {i}u) {{ src = clamp(shade{i}(p.xyz,l.b.x,l.b.y,l.a),vec4f(0.),vec4f(1.)); }}")
    return "\n".join(declarations)+"\n"+base.replace("var src = l.a;","var src = l.a;\n"+"\n".join(calls))


def serve(pipe,layers,count):
    if __package__:
        from .gpu import Compositor
    else:
        from gpu import Compositor
    try:
        device = Compositor(layers,count)
        pipe.send(True)
        while True:
            seconds,tempo,args = pipe.recv()
            device.clock(seconds,tempo)
            pipe.send(device.compose(*args))
    except (EOFError,BrokenPipeError):
        pass
    except Exception:
        pipe.send(False)
    finally:
        pipe.close()


class Worker:
    def __init__(self):
        self.process = None
        self.clock = (0.,120.)

    def configure(self,layers,count):
        ctx = multiprocessing.get_context("spawn")
        self.pipe,child = ctx.Pipe()
        self.process = ctx.Process(target=serve,args=(child,layers,count),daemon=True)
        self.process.start()
        child.close()
        self.receive(6.)

    def receive(self,timeout):
        try:
            if not self.pipe.poll(timeout):
                raise TimeoutError("Shader deadline exceeded")
            result = self.pipe.recv()
            if result is False:
                raise ValueError("Shader compilation or execution failed")
            return result
        except Exception:
            self.close()
            raise

    def compose(self,*args):
        self.pipe.send((*self.clock,args))
        return self.receive(.25)

    def close(self):
        if self.process:
            self.pipe.close()
            if self.process.is_alive():
                self.process.kill()
            self.process.join(.1)
            self.process = None

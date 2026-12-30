"""Small deterministic expression graphs. No executable expressions or imports from shows."""
import math
import re


def number(x, low=-10000, high=10000):
    if type(x) not in (int,float) or not low<=x<=high:
        raise ValueError(f"number outside {low}..{high}")
    return float(x)


def controls(look):
    values = look.get("variables",{})
    if not isinstance(values,dict) or len(values)>64:
        raise ValueError("Invalid variable snapshot")
    return {"tempo":number(look.get("tempo",12000),0,30000),
            "variables":{str(k):number(v,0,65535) for k,v in values.items()
                         if str(k) in {str(n) for n in range(1,65)}}}


class Graph:
    def __init__(self, spec, raster):
        if not isinstance(spec,list) or not 1<=len(spec)<=32:
            raise ValueError("Use 1–32 nodes")
        self.inputs = controls({})
        self.order = []
        items = {}
        for i,row in enumerate(spec):
            key = row.get("id") if isinstance(row,dict) else None
            if not isinstance(key,str) or not re.fullmatch("[a-zA-Z0-9_-]{1,24}",key) or key in items:
                raise ValueError(f"Node {i+1}: duplicate or invalid ID")
            items[key] = row
        self.output = key
        done,active = set(),set()

        def visit(key):
            if key in active:
                raise ValueError(f"Loop at node {key}")
            if key in done:
                return
            active.add(key)
            row = items[key]
            op = row.get("op")
            refs = row.get("inputs",[])
            counts = {"noise":(0,1),"wave":(0,1),"gradient":(0,1),"shape":(0,1),
                      "picture":(0,1),"time":(0,),"tempo":(0,),"variable":(0,),
                      "mix":(3,),"colour":(0,),"move":(0,1,2)}
            if (not isinstance(op,str) or op not in counts or not isinstance(refs,list)
                    or len(refs) not in counts[op]):
                raise ValueError(f"Node {key}: unknown operation or wrong input count")
            for ref in refs:
                if not isinstance(ref,str) or ref not in items:
                    raise ValueError(f"Node {key}: missing input")
                visit(ref)
            try:
                value = None
                if op=="picture":
                    value = raster(row.get("raster"))
                elif op=="colour":
                    rgba = row.get("value")
                    if not isinstance(rgba,list) or len(rgba)!=4:
                        raise ValueError("expected RGBW")
                    value = tuple(number(v,0,1) for v in rgba)
                elif op=="variable":
                    if type(row.get("number")) is not int:
                        raise ValueError("expected variable number")
                    number(row["number"],1,64)
                    value = str(row["number"])
                elif op=="move":
                    value = (number(row.get("x",0)),number(row.get("y",0)))
                else:
                    value = number(row.get("scale",1))
            except (TypeError, ValueError) as error:
                raise ValueError(f"Node {key}: {error}") from None
            self.order.append((key,op,tuple(refs),value))
            active.remove(key)
            done.add(key)
        for key in items:
            visit(key)

    def evaluate(self, xyz, seconds, linear=False):
        result = {}
        for key,op,refs,v in self.order:
            args = [result[r] for r in refs]
            x,y = (args[0] if args else xyz)[:2]
            if op=="colour":
                result[key] = v
                continue
            if op=="move":
                amount = args[1][0] if len(args)==2 else 1.
                result[key] = ((x-v[0]*amount)%1,(y-v[1]*amount)%1,0.,0.)
                continue
            if op=="mix":
                a,b,t = args
                f = min(1,max(0,t[0]))
                result[key] = tuple(u+(w-u)*f for u,w in zip(a,b))
                continue
            if op=="picture":
                w,h,raw = v
                index = min(h-1,max(0,int((1-y)*h)))*w+min(w-1,max(0,int(x*w)))
                r,g,b,a = raw[index*4:index*4+4]
                def channel(c):
                    t = c/255
                    if linear:
                        t = t/12.92 if t<=.04045 else ((t+.055)/1.055)**2.4
                    return t*a/255
                result[key] = (channel(r),channel(g),channel(b),0.)
                continue
            if op=="time":
                n = seconds*v
            elif op=="tempo":
                n = self.inputs["tempo"]/6000*v
            elif op=="variable":
                n = self.inputs["variables"].get(v,65535)/65535
            elif op=="wave":
                n = .5+.5*math.sin(math.tau*x*v)
            elif op=="noise":
                n = (math.sin((x*12.9898+y*78.233)*v)*43758.5453)%1
            elif op=="shape":
                n = float(math.hypot(x-.5,y-.5)<=v*.5)
            else:
                n = x*v
            result[key] = (n,n,n,0.)
        return tuple(min(1.,max(0.,x)) for x in result[self.output])

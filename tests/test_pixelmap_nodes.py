import unittest
from plugins.pixelmap import nodes, pixelmap as p
import test_distributed_pixelmap as fixtures

NET = [{"op":"time","id":"clock"},{"op":"wave","id":"wave","inputs":["clock"]},
       {"op":"variable","id":"v","number":3},
       {"op":"gradient","id":"g"},
       {"op":"mix","id":"out","inputs":["wave","g","v"]}]


class GraphTests(unittest.TestCase):
    def test_nodes(self):
        def sample(op,**fields):
            graph = nodes.Graph([dict(id="out",op=op,**fields)],p.parse_raster)
            graph.inputs = nodes.controls({"tempo":6000,"variables":{"1":0}})
            return graph.evaluate((.25,.5,.75),.125)
        self.assertEqual(sample("time")[0],.125)
        self.assertEqual(sample("tempo")[0],1)
        self.assertEqual(sample("gradient")[0],.25)
        self.assertEqual(sample("variable",number=1)[0],0)
        self.assertEqual(sample("colour",value=[0,0,1,0]),(0,0,1,0))
        self.assertEqual(sample("wave")[0],1)
        self.assertEqual(sample("shape")[0],1)
        self.assertEqual(sample("move",x=.25)[0],0)
        self.assertEqual(sample("picture",raster=fixtures.LAYERS[2]["raster"])[0],128/255)
        self.assertEqual(sample("noise"),sample("noise"))
        graph = nodes.Graph(NET,p.parse_raster)
        self.assertEqual(graph.evaluate((.25,.5,.75),.125)[0],.25)

    def test_invalid(self):
        for spec in ([],[dict(id=str(n),op="time") for n in range(33)],
                     [dict(id="a",op="wave",inputs=["b"]),dict(id="b",op="wave",inputs=["a"])],
                     [dict(id="a",op="wave",inputs=["missing"])],NET+NET):
            with self.assertRaises(ValueError):
                nodes.Graph(spec,p.parse_raster)

    def test_worker(self):
        base = fixtures.DistributionTests
        base.setUpClass()
        self.addCleanup(base.tearDownClass)
        self.cert,self.key,self.pin = base.cert,base.key,base.pin
        endpoints = [base.worker(self)[0] for _ in range(2)]
        spec = [dict(kind="nodes",nodes=NET)]
        c = base.coordinator(self,endpoints,spec,8,frame_timeout=1)
        layers = p.parse_layers(spec)
        positions = [((i/8,0.,0.),True) for i in range(8)]
        for variable in (0,15000,65535):
            c.inputs = layers[0].raster.inputs = nodes.controls({"variables":{"3":variable}})
            args = (positions,[False]*8,.125,None)
            self.assertEqual(c.compose(*args),tuple(p.compose_linear(layers,*args)))

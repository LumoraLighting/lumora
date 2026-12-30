import ctypes as c
import unittest
from unittest.mock import Mock, patch
from plugins.pixelmap import ndi


class RuntimeTests(unittest.TestCase):
    def test_missing(self):
        with patch.object(ndi,"load",side_effect=OSError):
            d = ndi.Directory()
            self.assertIn("Install",d.message)
            d.close()

    def test_list_select_frame_and_loss(self):
        lib = Mock()
        rows = (ndi.Source*2)(ndi.Source(b"A",None),ndi.Source(b"B",None))
        def find(_, count):
            count._obj.value = 2
            return rows
        lib.NDIlib_find_get_current_sources.side_effect = find
        with patch.object(ndi,"load",return_value=lib):
            d = ndi.Directory()
            d.refresh()
            self.assertEqual(d.items,[b"A",b"B"])
            lib.NDIlib_recv_create_v3.assert_not_called()
            request = dict(ndi_name="B",width=1,height=1)
            receiver = ndi.Receiver(d,request,256)
            self.assertEqual(lib.NDIlib_recv_create_v3.call_args.args[0]._obj.source.name,b"B")
            raw = c.create_string_buffer(b"abcd")
            def capture(_,pointer,*args):
                f = pointer._obj
                f.width = f.height = 1
                f.stride = 4
                f.format = int.from_bytes(b"BGRX","little")
                f.data = c.addressof(raw)
                return 1
            lib.NDIlib_recv_capture_v3.side_effect = capture
            self.assertEqual(receiver.poll(),(1,1,bytes([99,98,97,255])))
            lib.NDIlib_recv_free_video_v2.assert_called_once()
            lib.NDIlib_recv_capture_v3.side_effect = None
            lib.NDIlib_recv_capture_v3.return_value = 0
            receiver.last -= 2
            with self.assertRaises(ValueError):
                receiver.poll()
            receiver.close()
            d.close()
            lib.NDIlib_recv_destroy.assert_called_once()
            lib.NDIlib_find_destroy.assert_called_once()

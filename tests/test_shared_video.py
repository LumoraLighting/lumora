import unittest
from unittest.mock import Mock, MagicMock, patch
from plugins.pixelmap import shared_video as shared


class SharedTests(unittest.TestCase):
    def test_optional(self):
        with patch.object(shared.importlib,"import_module",side_effect=ImportError):
            for platform, label in [("win32","SpoutGL"),("darwin","syphon"),("linux","Windows")]:
                self.assertIn(label,shared.Directory(platform).message)

    def test_spout(self):
        api = MagicMock()
        client = api.SpoutReceiver.return_value
        client.__enter__.return_value = client
        client.getSenderList.return_value = ["A"]
        client.getSenderWidth.return_value = client.getSenderHeight.return_value = 1
        client.isUpdated.return_value = False
        def receive(buf,*args):
            buf[:] = b"abcd"
            return True
        client.receiveImage.side_effect = receive
        with patch.object(shared.importlib,"import_module",return_value=api):
            directory = shared.Directory("win32")
            receiver = shared.Receiver(directory,dict(width=1,height=1,sender=0),256)
            self.assertEqual(receiver.poll(),(1,1,b"abcd"))
            client.getSenderList.return_value = []
            with self.assertRaises(ValueError):
                receiver.poll()
            receiver.close()
            client.releaseReceiver.assert_called_once()

    def test_syphon(self):
        api = Mock()
        item = Mock(app_name="App")
        item.name = "Picture"
        api.SyphonServerDirectory.return_value.servers = [item]
        client = api.SyphonMetalClient.return_value
        texture = client.new_frame_image
        texture.width.return_value = texture.height.return_value = 1
        texture.pixelFormat.return_value = 80
        api.copy_mtl_texture_to_bytes.return_value = b"abcd"
        with patch.object(shared.importlib,"import_module",return_value=api):
            directory = shared.Directory("darwin")
            self.assertEqual(directory.items[0][0],"App · Picture")
            receiver = shared.Receiver(directory,dict(width=1,height=1,sender=0),256)
            self.assertEqual(receiver.poll(),(1,1,b"cbad"))
            client.is_valid = False
            with self.assertRaises(ValueError):
                receiver.poll()
            receiver.close()
            directory.close()

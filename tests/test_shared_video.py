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

    def test_session_discovery_size_loss_and_relist(self):
        from plugins.pixelmap import pixelmap as p
        directory = shared.Directory
        api = MagicMock()
        client = api.SpoutReceiver.return_value
        client.__enter__.return_value = client
        client.getSenderList.return_value = []
        client.isUpdated.return_value = False
        client.isFrameNew.return_value = True
        client.getSenderWidth.return_value = client.getSenderHeight.return_value = 1

        def receive(buf,*args):
            client.createOpenGL.assert_called_once()
            buf[:] = bytes([255,0,0,255])
            return True

        client.receiveImage.side_effect = receive
        rig = [{"number":1,"id":"a","attributes":["red","green","blue"]}]
        settings = {"mapping":{"stream_input":"file","layers":[{"kind":"stream"}],
                               "strips":[{"targets":[{"id":"a"}]}]}}
        session = p.Session()
        self.addCleanup(session.close)

        def step():
            return session.step(settings,rig,0)

        with patch.object(shared,"Directory",side_effect=lambda:directory("win32")), \
                patch.object(shared.importlib,"import_module",return_value=api):
            token = step()[2]["source"]["token"]
            settings["_session_shared"] = {"id":"1","token":token}
            self.assertEqual(step()[2]["source"]["senders"],[])
            client.getSenderList.return_value = ["Front"]
            settings["_session_shared"]["id"] = "2"
            self.assertEqual(step()[2]["source"]["senders"],["Front"])
            request = dict(input="shared",token=token,id="large",sender=0,listing="2",width=512,height=1)
            settings["_session_video"] = request
            status = step()[2]["source"]
            self.assertIn("256",status["error"])
            self.assertEqual(status["senders"],["Front"])
            request.update(token=status["token"],width=1,id="stale",listing="1")
            status = step()[2]["source"]
            self.assertIn("current",status["error"])
            client.createOpenGL.assert_not_called()
            request.update(token=status["token"],id="play",listing="2")
            settings["_session_arm"] = step()[2]["arm"]
            _,held,status = step()
            self.assertTrue(status["armed"])
            self.assertEqual(held["a","red"],65535)
            session.accepted(held)
            client.getSenderList.return_value = []
            change,values,status = step()
            self.assertFalse(status["armed"])
            self.assertFalse(values)
            self.assertEqual(set(map(tuple,change["Set"]["gone"])),set(held))
            client.closeOpenGL.assert_called_once()

    def test_spout_context_lifetime_and_stall(self):
        directory = Mock(mac=False,items=[("A","A")])
        a,b = Mock(),Mock()
        directory.api.SpoutReceiver.side_effect = [a,b]
        a.getSenderList.return_value = ["A"]
        a.getSenderWidth.return_value = a.getSenderHeight.return_value = 1
        a.receiveImage.return_value = True
        a.isUpdated.return_value = True
        a.isFrameNew.return_value = True
        request = dict(width=1,height=1,sender=0)
        with patch.object(shared.time,"monotonic",return_value=0) as clock:
            first = shared.Receiver(directory,request,256)
            second = shared.Receiver(directory,request,256)
            self.addCleanup(second.close)
            self.addCleanup(first.close)
            self.assertIsNone(first.poll())
            a.isUpdated.return_value = False
            a.isFrameNew.return_value = False
            self.assertIsNone(first.poll())
            a.isFrameNew.return_value = True
            self.assertIsNotNone(first.poll())
            a.isFrameNew.return_value = False
            clock.return_value = 1.24
            self.assertIsNotNone(first.poll())
            clock.return_value = 1.26
            with self.assertRaises(ValueError):
                first.poll()
            first.close()
            a.closeOpenGL.assert_not_called()
            second.close()
            a.closeOpenGL.assert_called_once()

    def test_syphon_nonblocking_listing_and_texture_bounds(self):
        api = Mock()
        item = Mock(app_name="App")
        item.name = "Picture"
        class FakeDirectory:
            run_loop_interval = 1.0

            @property
            def servers(inner):
                inner.update_run_loop()
                return [item]

            def update_run_loop(inner):
                self.assertEqual(inner.run_loop_interval,0)

        api.SyphonServerDirectory.return_value = FakeDirectory()
        texture = api.SyphonMetalClient.return_value.new_frame_image
        texture.width.return_value = 4097
        texture.height.return_value = 1
        with patch.object(shared.importlib,"import_module",return_value=api):
            directory = shared.Directory("darwin")
            self.assertEqual(len(directory.items),1)
            receiver = shared.Receiver(directory,dict(width=128,height=1,sender=0),127)
            with self.assertRaisesRegex(ValueError,"127"):
                receiver.poll()
            receiver = shared.Receiver(directory,dict(width=127,height=1,sender=0),127)
            self.addCleanup(receiver.close)
            with self.assertRaises(ValueError):
                receiver.poll()
            api.copy_mtl_texture_to_bytes.assert_not_called()

    def test_resize_bgra(self):
        self.assertEqual(shared.resize(bytes(range(16)),2,2,1,2,True),
                         (1,2,bytes([2,1,0,3,10,9,8,11])))

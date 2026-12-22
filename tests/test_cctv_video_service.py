"""The trusted service beside the sandbox: cameras, encoder and a fixed set of NVIDIA calls."""

import asyncio
import importlib
from pathlib import Path
import sys
from types import SimpleNamespace

from fastapi.testclient import TestClient
import httpx
import pytest

from cctv_operator.payloads.domain.history_encoder import CameraEmbeddings
from cctv_operator.payloads.domain.preview import Preview, records
from test_cctv_realtime_history import coat

SOURCE = Path(__file__).resolve().parents[1] / "cctv_operator/payloads/vss/video"


@pytest.fixture
def video(monkeypatch):
    names = ("service", "preview", "encoder")
    saved = {name: sys.modules.pop(name) for name in names if name in sys.modules}
    monkeypatch.syspath_prepend(str(SOURCE))
    yield SimpleNamespace(**{name: importlib.import_module(name) for name in names})
    for name in names:
        sys.modules.pop(name, None)
    sys.modules.update(saved)


class Camera:
    """A decoded stream that ends after two pictures, or a camera that refuses."""

    def __init__(self, frames):
        self.pictures, self.closed = frames, False
        self.streams = SimpleNamespace(video=[SimpleNamespace(width=1280, height=720, thread_type="")])

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.closed = True

    def decode(self, video):
        from io import BytesIO
        from PIL import Image

        for picture in self.pictures:
            yield SimpleNamespace(to_image=lambda: Image.open(BytesIO(picture)))


def test_preview_reports_frames_and_failures_then_closes_with_its_reader(video, monkeypatch):
    monkeypatch.setattr(video.preview, "FRAMES_PER_SECOND", 1e9)
    camera, waits = Camera([coat("red"), coat("blue")]), []
    attempts = iter([OSError("rtsp://private:password@camera"), camera])

    def connect(uri):
        value = next(attempts)
        if isinstance(value, Exception):
            raise value
        return value

    stream = video.preview.records("rtsp://camera/live", connect=connect, wait=waits.append)
    sent = [next(stream) for _ in range(5)]
    assert not camera.closed
    stream.close()
    assert camera.closed and waits == [2]
    assert b"password" not in b"".join(sent)

    # Transport chunks never line up with records.
    data = b"".join(sent)
    received = list(records(data[start:start + 7] for start in range(0, len(data), 7)))
    assert [bool(jpeg) for _, jpeg in received] == [False, False, False, True, True]
    reader = Preview()
    for fields, jpeg in received[:3]:
        reader._record(fields, jpeg)
    assert "Check the camera connection" in reader.error and not reader.status()["connected"]
    for fields, jpeg in received[3:]:
        reader._record(fields, jpeg)
    assert reader.error is None and reader.status()["connected"] and reader.status()["width"] == 1280
    assert len(reader._frames) == reader.frame_number == 2 and reader.jpeg.startswith(b"\xff\xd8")


@pytest.mark.asyncio
async def test_a_reader_that_leaves_closes_its_camera(video, monkeypatch):
    closed = []

    def frames(uri):
        try:
            while True:
                yield video.preview.record()
        finally:
            closed.append(uri)

    monkeypatch.setattr(video.service, "records", frames)
    response = await video.service.preview(video.service.Camera(uri="rtsp://camera/live"))
    asked = []

    async def receive():
        return {"type": "http.disconnect"} if len(asked) > 3 else await asyncio.sleep(0.01, {"type": "http.request"})

    async def send(message):
        asked.append(message)

    await response({"type": "http", "asgi": {"spec_version": "2.0"}}, receive, send)
    assert closed == ["rtsp://camera/live"]


@pytest.mark.parametrize("data", [b"x" * 5000, b'{"size": -1}\n', b'{"size": 99999999}\n'])
def test_preview_reader_rejects_an_unbounded_record(data):
    with pytest.raises(ValueError):
        list(records([data]))


class Reply(httpx.AsyncByteStream):
    async def __aiter__(self):
        yield b'{"code": "Resource'
        yield b'InUse"}'


def test_only_the_co_workers_nvidia_calls_and_real_cameras_pass(video, monkeypatch):
    seen = []

    def nvidia(request):
        seen.append((request.method, request.url.raw_path.decode()))
        return httpx.Response(409, stream=Reply(), headers={"content-type": "application/json", "x-request-id": "r",
                                                            "set-cookie": "private"})

    monkeypatch.setattr(video.service, "nvidia", httpx.AsyncClient(
        base_url="http://vlm/v1/", transport=httpx.MockTransport(nvidia)))
    with TestClient(video.service.app) as client:
        assert client.get("/health").status_code == 200
        response = client.delete("/v1/generate_captions/camera-1", params={"request_id": "old"})
        assert response.status_code == 409 and response.json() == {"code": "ResourceInUse"}
        assert response.headers["x-request-id"] == "r" and "set-cookie" not in response.headers
        for method, path in [("POST", "/v1/files"), ("GET", "/v1/streams/add"), ("DELETE", "/v1/models"),
                             ("DELETE", "/v1/streams/delete/"), ("DELETE", "/v1/streams/delete/a%2Fb"),
                             ("DELETE", "/v1/streams/delete/%2E%2E")]:
            assert client.request(method, path).status_code == 404, path
        for uri in ["http://10.0.0.1/admin", "file:///etc/passwd", "rtsp://", "/etc/passwd"]:
            added = client.post("/v1/streams/add", json={"streams": [{"id": "a", "liveStreamUrl": uri}]})
            shown = client.post("/preview", json={"uri": uri})
            assert added.status_code == shown.status_code == 422, uri
            assert "passwd" not in added.text and "admin" not in added.text + shown.text
        assert client.post("/v1/streams/add", json={"streams": [{"id": "a", "liveStreamUrl": "rtsps://camera/1"}]})
    assert seen == [("DELETE", "/v1/generate_captions/camera-1?request_id=old"), ("POST", "/v1/streams/add")]


def test_encoder_requests_match_the_service(video, monkeypatch):
    calls = []

    def encode(texts, image, prompt):
        calls.append((texts, image, prompt))
        return [[1.0] + [0.0] * 767] * (len(texts) + bool(image))

    monkeypatch.setattr(video.service.encoder, "encode", encode)
    with TestClient(video.service.app) as client:
        monkeypatch.setattr(httpx, "post", lambda url, json, timeout: client.post(url.removeprefix("http://video"), json=json))
        embeddings = CameraEmbeddings("http://video")
        jpeg = coat("red")
        assert len(embeddings.embed_media(SimpleNamespace(mime_type="image/jpeg", data=jpeg))["vector"]) == 768
        assert len(embeddings.embed_query("red coat " * 60)["vector"]) == 768
        assert calls[0] == ([], jpeg, None)
        assert calls[1][2] == "Retrieval-query" and len(calls[1][0]) == 3
        # Vectors from other weights must not enter the index.
        monkeypatch.setattr(video.service.encoder, "identity", "another-model")
        with pytest.raises(ValueError, match="Unexpected camera embeddings"):
            embeddings.embed_query("coat")

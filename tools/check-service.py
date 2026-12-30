#!/usr/bin/env python3
"""Exercise the local HTTP service and client without public network access."""
import argparse
import concurrent.futures
import http.client
import json
from pathlib import Path
import socket
import subprocess

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "examples/0.15/word_service"
FETCH = ROOT / "examples/0.14/fetch"


def check(panda):
    count = 48
    bad_requests = [
        (b"GET / HTTP/1.1\r\n\r\n", 400),
        (b"GET / HTTP/1.1\r\nHost: x\r\nHost: y\r\n\r\n", 400),
        (b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1048577\r\n\r\n", 413),
        (b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\n\xff", 400),
        (b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nContent-Length: 0\r\n\r\n", 400),
        (b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n", 400),
        (b"POST / HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\n\r\n", 417),
    ]
    total = count + len(bad_requests) + 6
    cmd = [panda, "serve", PROJECT, "--locked", "--listen", "127.0.0.1:0",
           "--workers", "4", "--max-requests", str(total)]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
        try:
            line = process.stdout.readline().decode().strip()
            assert line.startswith("Listening on http://127.0.0.1:"), line
            port = int(line.rsplit(":", 1)[1])
            origin = f"http://127.0.0.1:{port}"

            def request(method, path, data, status, expected):
                client = http.client.HTTPConnection("127.0.0.1", port, timeout=12)
                try:
                    client.request(method, path, data)
                    response = client.getresponse()
                    body = response.read()
                    assert response.status == status, (response.status, body)
                    assert response.getheader("Connection") == "close"
                    assert response.getheader("Content-Type") == "application/json; charset=utf-8"
                    if method == "HEAD":
                        assert body == b""
                    else:
                        assert len(body) == int(response.getheader("Content-Length"))
                        assert json.loads(body) == expected, (body, expected)
                finally:
                    client.close()

            url = origin + "/status"
            result = subprocess.run([panda, "run", FETCH, "--locked", "--allow-http", url,
                                     "--", url], capture_output=True, timeout=15)
            assert result.returncode == 0 and result.stdout == b"online\n", result
            request("HEAD", "/status", b"", 200, None)
            request("GET", "/counts", b"", 405, {"error": "POST required"})
            request("GET", "/missing", b"", 404, {"error": "unknown path"})
            request("POST", "/counts", b"{}", 400, {"error": "expected a text field"})
            for raw, code in bad_requests:
                with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
                    sock.sendall(raw)
                    with sock.makefile("rb") as data:
                        first = data.readline().split()
                        assert first[1] == str(code).encode(), first

            def post(i):
                word = f"msg{i}"
                body = json.dumps({"text": f"熊猫 {word} 熊猫"}, ensure_ascii=False).encode()
                request("POST", "/counts", body, 200, {"熊猫": 2, word: 1})

            with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
                list(pool.map(post, range(count)))
            request("GET", "/status", b"", 200, {"message": "online"})
            assert process.wait(timeout=10) == 0
            assert not process.stderr.read()
            print(f"HTTP service passed {total} local requests, including {count} concurrent jobs")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    args = parser.parse_args()
    check(args.panda.resolve())


if __name__ == "__main__":
    main()

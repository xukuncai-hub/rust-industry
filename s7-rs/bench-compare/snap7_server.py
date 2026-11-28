"""Snap7 reference S7 server for interop tests (port 1112).

    pip install python-snap7
    python bench-compare/snap7_server.py
"""

import time

from snap7.server import Server
from snap7.type import SrvArea

server = Server()
server.register_area(SrvArea.DB, 1, bytearray(1024))
server.register_area(SrvArea.MK, 0, bytearray(256))
server.register_area(SrvArea.PE, 0, bytearray(256))
server.register_area(SrvArea.PA, 0, bytearray(256))
server.register_area(SrvArea.TM, 0, bytearray(512))
server.register_area(SrvArea.CT, 0, bytearray(512))

print("Snap7 server listening on 127.0.0.1:1112", flush=True)
server.start(tcp_port=1112)
while True:
    time.sleep(1)
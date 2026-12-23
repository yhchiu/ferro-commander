"""FTP servers that differ from vsftpd.

Usage: pyftpd.py PORT FIRST_PASSIVE_PORT KIND, where KIND is

  mlsd    machine-readable listings, no TLS
  big5    file names in Big5
  tls13   TLS 1.3 and nothing older
  strict  renaming never replaces a file, and there is no EPSV
"""

import os
import sys

from OpenSSL import SSL
from pyftpdlib.authorizers import DummyAuthorizer
from pyftpdlib.filesystems import AbstractedFS, FilesystemError
from pyftpdlib.handlers import FTPHandler, TLS_FTPHandler
from pyftpdlib.servers import FTPServer

port, first_passive_port, kind = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]


class Big5FS(AbstractedFS):
    def format_mlsx(self, *arguments, **options):
        for line in super().format_mlsx(*arguments, **options):
            yield line.decode().encode("big5")


class Big5Handler(FTPHandler):
    abstracted_fs = Big5FS

    def push(self, text):
        super(FTPHandler, self).push(text.encode("big5"))

    def decode(self, data):
        return data.decode("big5")


class StrictFS(AbstractedFS):
    def rename(self, source, target):
        if os.path.lexists(target):
            raise FilesystemError("Cannot create a file when that file already exists.")
        super().rename(source, target)


class StrictHandler(FTPHandler):
    abstracted_fs = StrictFS
    proto_cmds = {name: about for name, about in FTPHandler.proto_cmds.items() if name != "EPSV"}


handler = {
    "mlsd": FTPHandler,
    "big5": Big5Handler,
    "tls13": TLS_FTPHandler,
    "strict": StrictHandler,
}[kind]
if kind == "tls13":
    handler.certfile = "/servers/server.pem"
    context = SSL.Context(SSL.TLS_SERVER_METHOD)
    context.set_min_proto_version(SSL.TLS1_3_VERSION)
    context.use_certificate_chain_file(handler.certfile)
    context.use_privatekey_file(handler.certfile)
    handler.ssl_context = context
    handler.tls_control_required = handler.tls_data_required = True

handler.authorizer = DummyAuthorizer()
handler.authorizer.add_user("tester", "not-a-secret", f"/srv/ftp-{kind}", perm="elradfmwMT")
handler.passive_ports = range(first_passive_port, first_passive_port + 50)
FTPServer(("127.0.0.1", port), handler).serve_forever()

"""Loopback-only FTPS fixture. No credentials, external paths or system trust changes."""
import pathlib
import socket
import ssl
import sys
import time

root, certificate, key, port_file = map(pathlib.Path, sys.argv[1:])
root = root.resolve()
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.minimum_version = ssl.TLSVersion.TLSv1_2
context.load_cert_chain(str(certificate), str(key))


def facts(path):
    meta = path.lstat()
    kind = 'OS.unix=slink' if path.is_symlink() else ('dir' if path.is_dir() else 'file')
    size = 1 if path.name == 'bad-size.bin' else meta.st_size
    if path.name == 'oversize.bin':
        size = 512 * 1024 * 1024 + 1
    if path.name.startswith('budget-'):
        size = 512 * 1024 * 1024
    size_fact = '' if path.name == 'unknown-size.bin' else f'size={size};'
    modified = time.strftime('%Y%m%d%H%M%S', time.gmtime(meta.st_mtime)) + f'.{meta.st_mtime_ns % 1000000000:09d}'
    return f'type={kind};{size_fact}modify={modified};unique={meta.st_dev}-{meta.st_ino}; {path.name}\r\n'


def session(connection):
    passive = None
    cwd = pathlib.PurePosixPath('/login')
    protected = False
    encrypted = False
    rename_from = None
    reader = None
    ascii_mode = False
    restart = 0

    def reply(message):
        connection.sendall((message + '\r\n').encode())

    def location(argument):
        absolute = pathlib.PurePosixPath(argument) if argument.startswith('/') else cwd / argument
        path = (root / str(absolute).lstrip('/')).resolve()
        path.relative_to(root)  # Refuse traversal and links out of our private fixture.
        return path

    try:
        connection.settimeout(5)
        reader = connection.makefile('rb')
        reply('220 Vernier loopback FTPS fixture')
        while True:
            line = reader.readline(65537)
            if not line or len(line) > 65536:
                break
            verb, _, argument = line.decode('utf-8').rstrip('\r\n').partition(' ')
            verb = verb.upper()
            if verb == 'AUTH' and not encrypted:
                reply('234 Begin TLS')
                reader.close()
                connection = context.wrap_socket(connection, server_side=True)
                reader = connection.makefile('rb')
                encrypted = True
            elif not encrypted:
                reply('530 TLS required')
            elif verb == 'USER':
                reply('331 Anonymous fixture')
            elif verb == 'PASS':
                reply('230 Logged in')
            elif verb == 'PBSZ':
                reply('200 PBSZ accepted')
            elif verb == 'PROT':
                protected = argument == 'P'
                reply('200 PROT accepted' if protected else '534 Protected data required')
            elif verb == 'PWD':
                reply('257 "' + str(cwd) + '"')
            elif verb == 'CWD':
                path = location(argument)
                if path.is_dir():
                    cwd = pathlib.PurePosixPath('/') / path.relative_to(root).as_posix()
                    reply('250 Directory changed')
                else:
                    reply('550 Missing directory')
            elif verb == 'TYPE':
                ascii_mode = argument.upper().startswith('A')
                reply('200 Accepted')
            elif verb == 'REST':
                restart = int(argument)
                reply('350 Restarting')
            elif verb in ('OPTS', 'NOOP'):
                reply('200 Accepted')
            elif verb == 'SYST':
                reply('215 UNIX Type: L8')
            elif verb in ('EPSV', 'PASV'):
                if passive:
                    passive.close()
                passive = socket.socket()
                passive.bind(('127.0.0.1', 0))
                passive.listen(1)
                passive.settimeout(5)
                port = passive.getsockname()[1]
                reply('229 Entering Extended Passive Mode (|||%s|)' % port if verb == 'EPSV'
                      else '227 Entering Passive Mode (127,0,0,1,%s,%s)' % divmod(port, 256))
            elif verb == 'MKD':
                path = location(argument)
                if path.name == 'race-created' and not path.exists():
                    path.mkdir()
                    (path / 'keep').write_bytes(b'keep')
                try:
                    path.mkdir()
                    reply('257 Directory created')
                except OSError:
                    reply('550 Directory exists or cannot be created')
            elif verb == 'RNFR':
                rename_from = location(argument)
                reply('350 Rename accepted' if rename_from.is_file() else '550 Missing staging file')
            elif verb == 'RNTO':
                destination = location(argument)
                if destination.name == 'reject.bin':
                    reply('550 Fixture rejects publication')
                elif rename_from is not None:
                    rename_from.replace(destination)
                    rename_from = None
                    reply('250 Renamed')
                else:
                    reply('503 RNFR required')
            elif verb == 'SIZE':
                path = location(argument)
                reply('213 ' + str(path.stat().st_size) if path.is_file() else '550 Missing file')
            elif verb in ('STOR', 'RETR', 'NLST', 'MLSD'):
                if not protected or passive is None:
                    reply('534 Protected passive data required')
                    continue
                path = location(argument) if argument else location('.')
                if verb == 'RETR' and not path.is_file():
                    reply('550 Missing file')
                    continue
                reply('150 Opening protected data channel')
                restart = 0 if verb != 'RETR' else restart
                raw, _ = passive.accept()
                raw.settimeout(5)
                data = context.wrap_socket(raw, server_side=True)
                failed = False
                try:
                    if verb == 'STOR':
                        content = bytearray()
                        while True:
                            block = data.recv(65536)
                            if not block:
                                break
                            content.extend(block)
                            if len(content) > 1024 * 1024:
                                raise ValueError('Fixture upload limit')
                        failed = content.startswith(b'VERNIER_FAIL_UPLOAD')
                        if ascii_mode:
                            content = content.replace(b'\r\n', b'\n')
                        path.write_bytes(content[:5] if failed else content)
                    elif verb == 'RETR':
                        failed = path.name == 'fail-download.bin'
                        content = path.read_bytes()[restart:]
                        if ascii_mode:  # Network ASCII: server sends CRLF line endings.
                            content = content.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
                        data.sendall(b'partial' if failed else content)
                        if path.name == 'change-after-read.txt':
                            path.write_bytes(b'after!')
                    elif verb == 'MLSD':
                        data.sendall(''.join(facts(p) for p in sorted(path.iterdir())).encode())
                    else:
                        data.sendall(''.join(p.name + '\r\n' for p in sorted(path.iterdir())).encode())
                    try:
                        data.unwrap().close()
                    except (OSError, ValueError):
                        pass
                finally:
                    data.close()
                    passive.close()
                    passive = None
                reply('426 Fixture aborts upload' if failed else '226 Transfer complete')
            elif verb == 'QUIT':
                reply('221 Goodbye')
                break
            else:
                reply('502 Unsupported fixture command')
    except (OSError, ValueError):
        pass  # Expected for rejected certificates/hostnames and disconnected clients.
    finally:
        if reader:
            reader.close()
        connection.close()
        if passive:
            passive.close()


with socket.socket() as listener:
    listener.bind(('127.0.0.1', 0))
    listener.listen(8)
    port_file.write_text(str(listener.getsockname()[1]))
    while True:
        session(listener.accept()[0])

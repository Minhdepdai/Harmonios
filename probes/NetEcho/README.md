# NetEcho: real iOS Darwin socket probe

`NetEcho.c` is a standalone ARM64 iOS executable. It uses only libSystem's
Darwin/POSIX API and emits `NET_GUEST_JSON` records on stderr. It does not create
a UIKit scene, use ArkTS Network Kit, perform DNS, or emulate a network stack.

Coverage:

- socket creation and close;
- IPv4 `connect`, including `ECONNREFUSED` on loopback port 1;
- `F_GETFL`/`F_SETFL`, `O_NONBLOCK`, and `EINPROGRESS` completion;
- `poll`/`select` write readiness and Socket `EVFILT_WRITE`/`EVFILT_READ`;
- `getsockopt(SO_ERROR)` for success and refused, including a second read clearing the error;
- `send`/`recv`, `sendto`/`recvfrom`, and Socket FD `write`/`read`;
- successful partial-I/O loops, payload comparison, `shutdown`, and close.

The main exchange sends three 31-byte messages (93 bytes total). Expected
SHA-256: `b1940ecf606ab4f3e98439fd84b241c8ca05ef42ad52078285282bbb220c7f33`.

## Build

```sh
# Defaults: 10.0.0.2:51097. Override only with a numeric IPv4 address.
NET_ECHO_HOST=10.0.0.2 NET_ECHO_PORT=51097 ./probes/NetEcho/build.sh
```

The script uses the local iOS 27 SDK and the same development signing inputs as
the other probes. Set `CODE_SIGN_IDENTITY` and `PROVISIONING_PROFILE` to override
them. Outputs are `artifact/NetEcho.app` and `artifact/NetEcho.ipa`.

## Independent echo server

Run on the Mac at the configured address:

```sh
python3 -u - <<'PY'
import hashlib, socket
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("0.0.0.0", 51097))
s.listen(1)
print("LISTENING", flush=True)
c, address = s.accept()
print("ACCEPT", address, flush=True)
h = hashlib.sha256()
total = 0
with c:
    while True:
        data = c.recv(113)
        if not data:
            break
        total += len(data)
        h.update(data)
        c.sendall(data)
print("COMPLETE", total, h.hexdigest(), flush=True)
PY
```

Do not use `127.0.0.1` on the phone to mean the Mac.

## HarmonyOS debug

```sh
harmonios install probes/NetEcho/artifact/NetEcho.ipa \
  --device 10.0.0.140:37269 --no-launch --output artifacts/net1/app-install

harmonios debug org.harmonios.net.echo \
  --device 10.0.0.140:37269 --timeout 60 --no-screenshot \
  --output artifacts/net1/app-debug
```

A final process exit or an outer diagnostic timeout is not itself the network
result. Acceptance requires the actual `start`, `echo_connect`, three
`echo_round_trip`, `shutdown`, `close`, and `pass` records, plus matching server
bytes/hash. Negative-case records must contain Darwin `ECONNREFUSED=61` and
`EINPROGRESS=36`. Readiness acceptance additionally requires `poll_write`,
`select_write`, `kevent_write`, `kevent_read`, `socket_error_connect`, and
`socket_error_clear`.

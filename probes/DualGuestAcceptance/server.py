#!/usr/bin/env python3
"""Independent HTTP receipt stream for the real guest socket acceptance."""
import argparse,json,time,threading,shutil
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlsplit,parse_qs
parser=argparse.ArgumentParser();parser.add_argument('--host',default='10.0.0.2');parser.add_argument('--port',type=int,default=51098);parser.add_argument('--max-seconds',type=int,default=600);args=parser.parse_args()
if not 1<=args.max_seconds<=3600:parser.error('--max-seconds must be 1..3600')
if shutil.disk_usage(Path(__file__).resolve().parent).free<8*1024**3:raise SystemExit('8 GiB disk reserve')
log_lock=threading.Lock()
def emit(record):
    # Keep the JSON and newline together across concurrent guest requests.
    with log_lock:print(json.dumps(record),flush=True)
class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        path=urlsplit(self.path);parts=path.path.split('/');query=parse_qs(path.query)
        if len(parts)!=3 or parts[1]!='guest' or parts[2] not in ['A','B']:
            self.send_error(404);return
        try:values={name:int(query[name][0]) for name in ['seq','ticks','clicks']}
        except (KeyError,ValueError):self.send_error(400);return
        guest=parts[2];body=f'OK {guest} {values["seq"]}\n'.encode()
        self.send_response(200);self.send_header('Content-Length',str(len(body)));self.send_header('Connection','close');self.end_headers();self.wfile.write(body)
        emit({'type':'receipt','guest':guest,'peer':self.client_address[0],'timeNs':time.time_ns(),**values,'reply':body.decode().strip()})
    def log_message(self,*args):pass
server=ThreadingHTTPServer((args.host,args.port),Handler)
server.daemon_threads=True
stop=threading.Timer(args.max_seconds,server.shutdown);stop.daemon=True;stop.start()
emit({'type':'listening','host':args.host,'port':args.port,'maxSeconds':args.max_seconds})
try:server.serve_forever(poll_interval=0.2)
except KeyboardInterrupt:pass
finally:
    stop.cancel();server.server_close()
    emit({'type':'stopped','timeNs':time.time_ns()})

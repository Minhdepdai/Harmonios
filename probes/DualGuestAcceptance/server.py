#!/usr/bin/env python3
"""Independent HTTP receipt stream for the real guest socket acceptance."""
import argparse,json,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlsplit,parse_qs
parser=argparse.ArgumentParser();parser.add_argument('--host',default='10.0.0.2');parser.add_argument('--port',type=int,default=51098);args=parser.parse_args()
class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        path=urlsplit(self.path);parts=path.path.split('/');query=parse_qs(path.query)
        if len(parts)!=3 or parts[1]!='guest' or parts[2] not in ['A','B']:
            self.send_error(404);return
        try:values={name:int(query[name][0]) for name in ['seq','ticks','clicks']}
        except (KeyError,ValueError):self.send_error(400);return
        guest=parts[2];body=f'OK {guest} {values["seq"]}\n'.encode()
        self.send_response(200);self.send_header('Content-Length',str(len(body)));self.send_header('Connection','close');self.end_headers();self.wfile.write(body)
        print(json.dumps({'type':'receipt','guest':guest,'peer':self.client_address[0],'timeNs':time.time_ns(),**values,'reply':body.decode().strip()}),flush=True)
    def log_message(self,*args):pass
server=ThreadingHTTPServer((args.host,args.port),Handler)
print(json.dumps({'type':'listening','host':args.host,'port':args.port}),flush=True)
server.serve_forever()

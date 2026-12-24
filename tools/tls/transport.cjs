// Loopback only. Record actual socket identity, TLS and ALPN, not client declarations.
'use strict';
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const http2 = require('node:http2');
const net = require('node:net');
const { gzipSync } = require('node:zlib');

const host = '127.0.0.1';
const cert = fs.readFileSync(process.argv[2]);
const key = fs.readFileSync(process.argv[3]);
const ids = new WeakMap();
let lastId = 0;
const tunnels = [];
const pending = {};

function listen(server) {
    return new Promise((resolve, reject) => {
        server.once('error', reject);
        server.listen(0, host, () => resolve(server.address().port));
    });
}

function serve(maxVersion) {
    const server = http2.createSecureServer({
        allowHTTP1: true, key, cert, minVersion: 'TLSv1.2', maxVersion,
    });
    server.on('request', (req, res) => {
        if (req.url === '/stall-headers') return;
        if (req.url === '/stall-body') return res.write('partial');
        if (req.url === '/drip') {
            // Per-frame reads make progress even though the total exceeds read_timeout.
            res.write('0');
            let chunk = 1;
            const timer = setInterval(() => {
                if (chunk === 9) return res.end('9');
                res.write(String(chunk++));
            }, 50);
            res.once('close', () => clearInterval(timer));
            return;
        }
        if (req.url === '/cancel' || req.url === '/close' || req.url === '/profile-close') {
            if (req.url === '/profile-close') res.write('partial');
            pending[req.url] = 'started';
            res.once('close', () => { pending[req.url] = 'disconnected'; });
            return;
        }
        const tls = req.httpVersionMajor === 2 ? req.stream.session.socket : req.socket;
        if (!ids.has(tls)) ids.set(tls, ++lastId);
        const info = JSON.stringify([tls.getProtocol(), req.httpVersion, req.headers['user-agent']]);
        if (req.url === '/page') {
            res.setHeader('content-type', 'text/html');
            return res.end(`<script>globalThis.seen = {main: ${info}}</script>`);
        }
        if (req.url === '/worker.js') {
            res.setHeader('content-type', 'text/javascript');
            return res.end(`onmessage = () => postMessage(${info})`);
        }
        res.setHeader('content-type', 'application/json');
        if (req.url === '/info') return res.end(info);
        if (req.url === '/pending') return res.end(JSON.stringify(pending));
        const gzip = (req.headers['accept-encoding'] || '').split(/,\s*/).includes('gzip');
        const body = JSON.stringify(req.url === '/tunnels' ? tunnels : {
            id: ids.get(tls), tls: tls.getProtocol(), alpn: tls.alpnProtocol,
            cipher: tls.getCipher().standardName,
            http: req.httpVersion, gzip,
        });
        if (gzip) res.setHeader('content-encoding', 'gzip');
        res.end(gzip ? gzipSync(body) : body);
    });
    return listen(server);
}

async function start() {
    const port = await serve('TLSv1.3');
    const limited = await serve('TLSv1.2');
    // Not a general proxy: respond only to the fixture's absolute-form request,
    // and tunnel only to our local TLS server regardless of the supplied Host.
    const marker = (req, res) => {
        if (req.url !== `http://${host}:${port}/marker`) res.statusCode = 400;
        res.end('proxy');
    };
    const tunnel = (req, socket, head) => {
        if (![host, 'localhost'].some(name => req.url === `${name}:${port}`)) return socket.destroy();
        tunnels.push(req.url);
        const origin = net.connect(port, host, () => {
            socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
            if (head.length) origin.write(head);
            socket.pipe(origin).pipe(socket);
        });
        socket.on('error', () => origin.destroy());
        origin.on('error', () => socket.destroy());
        socket.on('close', () => origin.destroy());
    };
    const proxy = http.createServer(marker).on('connect', tunnel);
    const secure = https.createServer({key, cert}, marker).on('connect', tunnel);
    // Accept TCP but never complete TLS. Only the connection budget should expire.
    const stalled = net.createServer(socket => socket.on('error', () => socket.destroy()));
    console.log(JSON.stringify({port, limited, proxy: await listen(proxy),
        secure: await listen(secure), stalled: await listen(stalled)}));
}

process.stdin.on('end', () => process.exit(0)).resume();
setTimeout(() => process.exit(2), 90000).unref();
start();

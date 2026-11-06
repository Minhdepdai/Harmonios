#!/usr/bin/env node
// Compatibility launcher for HOScrcpy 1.0.18, whose SDK uses port 8710 by
// default instead of reading HDC_SERVER_PORT. Every device command is still
// executed by the real hdc binary; only the loopback server address is mapped.
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const selfPath = fileURLToPath(import.meta.url);
const sdkHome = process.env.DEVECO_SDK_HOME || '';
const candidates = [
  process.env.HDC_COMPAT_REAL_HDC,
  process.env.HDC_PATH,
  sdkHome && join(sdkHome, 'default', 'openharmony', 'toolchains', 'hdc'),
  sdkHome && join(sdkHome, 'default', 'openharmony', 'toolchains', 'hdc.exe'),
  sdkHome && join(sdkHome, 'openharmony', 'toolchains', 'hdc'),
  sdkHome && join(sdkHome, 'openharmony', 'toolchains', 'hdc.exe'),
  '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc',
  '/Applications/DevEco Studio.app/Contents/sdk/default/openharmony/toolchains/hdc',
  'C:\\Program Files\\Huawei\\DevEco Studio\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
  'C:\\Program Files\\Huawei\\command-line-tools\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
  '/usr/local/bin/hdc',
  '/opt/homebrew/bin/hdc',
].filter((candidate) => candidate && candidate !== selfPath);
const realHdc = candidates.find((candidate) => existsSync(candidate)) || 'hdc';
const actualPort = String(process.env.HDC_SERVER_PORT || '8710').trim() || '8710';
const args = process.argv.slice(2);

for (let index = 0; index < args.length - 1; index += 1) {
  if (args[index] !== '-s') continue;
  const address = args[index + 1];
  const match = /^(.*):(\d+)$/.exec(address);
  if (match && match[2] === '8710' && actualPort !== '8710') {
    args[index + 1] = `${match[1]}:${actualPort}`;
  }
}

const child = spawn(realHdc, args, {
  shell: false,
  stdio: 'inherit',
  windowsHide: true,
});
child.on('error', (error) => {
  console.error(`hdc compatibility launcher: ${error.message}`);
  process.exitCode = 1;
});
child.on('exit', (code, signal) => {
  if (signal) {
    try { process.kill(process.pid, signal); } catch { process.exitCode = 1; }
  } else {
    process.exitCode = code === null ? 1 : code;
  }
});

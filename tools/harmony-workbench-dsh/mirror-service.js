// Self-contained live mirroring for the HarmonyOS workbench, using only hdc.
//
// No Java, no scrcpy jar, no H.264 decoder: the device's own snapshot_display
// produces JPEG frames, which are polled here and rendered as an <img> in the
// Client. Touch, keys, text and screenshots all go through `uitest uiInput`.
import { execFile } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import os from 'node:os'

const PLUGIN_DIR = dirname(fileURLToPath(import.meta.url))
const REMOTE_FRAME = '/data/local/tmp/harmony-workbench-frame.jpeg'
const LOCAL_FRAME = join(os.tmpdir(), 'harmony-workbench-frame.jpeg')

const HDC_CANDIDATES = [
  '/usr/local/bin/hdc',
  '/opt/homebrew/bin/hdc',
  '/opt/huawei/command-line-tools/sdk/default/openharmony/toolchains/hdc',
  '/opt/DevEco Studio/sdk/default/openharmony/toolchains/hdc',
  'C:\\Program Files\\Huawei\\DevEco Studio\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
  'C:\\Program Files\\Huawei\\command-line-tools\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
]

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function run(exe, args) {
  return new Promise((resolve) => {
    execFile(exe, args, { maxBuffer: 8 * 1024 * 1024, windowsHide: true }, (error, stdout, stderr) => {
      if (error) {
        resolve({
          ok: false,
          exitCode: typeof error.code === 'number' ? error.code : -1,
          stdout: String(stdout || ''),
          stderr: String(stderr || error.message || ''),
        })
      } else {
        resolve({ ok: true, exitCode: 0, stdout: String(stdout || ''), stderr: String(stderr || '') })
      }
    })
  })
}

function candidatesFromEnv(sdk) {
  if (!sdk) return []
  const sep = sdk.includes('\\') ? '\\' : '/'
  return [
    sdk + sep + 'default' + sep + 'openharmony' + sep + 'toolchains' + sep + 'hdc.exe',
    sdk + sep + 'default' + sep + 'openharmony' + sep + 'toolchains' + sep + 'hdc',
    sdk + sep + 'openharmony' + sep + 'toolchains' + sep + 'hdc.exe',
    sdk + sep + 'openharmony' + sep + 'toolchains' + sep + 'hdc',
    sdk + sep + 'hdc.exe',
    sdk + sep + 'hdc',
  ]
}

// Minimal JPEG SOF parser: frame dimensions are needed to map taps to device
// coordinates without depending on an image library.
function jpegSize(bytes) {
  if (!bytes || bytes.length < 4 || bytes[0] !== 0xff || bytes[1] !== 0xd8) return null
  let i = 2
  while (i + 9 < bytes.length) {
    if (bytes[i] !== 0xff) { i += 1; continue }
    const marker = bytes[i + 1]
    if (marker === 0xd8 || marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) { i += 2; continue }
    const length = (bytes[i + 2] << 8) | bytes[i + 3]
    if (length < 2) return null
    if ((marker >= 0xc0 && marker <= 0xc3) || (marker >= 0xc5 && marker <= 0xc7) ||
        (marker >= 0xc9 && marker <= 0xcb) || (marker >= 0xcd && marker <= 0xcf)) {
      return { width: (bytes[i + 7] << 8) | bytes[i + 8], height: (bytes[i + 5] << 8) | bytes[i + 6] }
    }
    i += 2 + length
  }
  return null
}

function bytesToBase64(bytes) {
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
  let out = ''
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i]
    const b1 = bytes[i + 1]
    const b2 = bytes[i + 2]
    out += alphabet[b0 >> 2]
    out += alphabet[((b0 & 3) << 4) | (b1 === undefined ? 0 : b1 >> 4)]
    out += b1 === undefined ? '=' : alphabet[((b1 & 15) << 2) | (b2 === undefined ? 0 : b2 >> 6)]
    out += b2 === undefined ? '=' : alphabet[b2 & 63]
  }
  return out
}

function killLoop(entry) {
  if (entry) entry.running = false
}

export class HarmonyMirrorService {
  constructor(config = {}) {
    this.config = config || {}
    this.sessions = new Map()
  }

  resolveHdcPath() {
    if (this.config.hdcPath) return { path: this.config.hdcPath, source: 'config' }
    const compat = join(PLUGIN_DIR, 'hdc-compat.js')
    if (existsSync(compat)) return { path: compat, source: 'bundled-compat' }
    const fromEnv = candidatesFromEnv(process.env.DEVECO_SDK_HOME)
    for (const path of fromEnv.concat(HDC_CANDIDATES)) {
      if (existsSync(path)) return { path, source: fromEnv.includes(path) ? 'DEVECO_SDK_HOME' : 'candidate' }
    }
    return { path: 'hdc', source: 'PATH' }
  }

  async envInfo() {
    const hdc = this.resolveHdcPath()
    const result = await run(hdc.path, ['version'])
    const available = result.ok || /hdc|ver:/i.test(result.stdout + result.stderr + String(result.exitCode))
    return {
      ok: true,
      mode: 'hdc-polling',
      hdc: {
        path: hdc.path,
        source: hdc.source,
        available,
        error: available ? undefined : (result.stderr || result.stdout || `hdc version 退出码 ${result.exitCode}`),
      },
    }
  }

  async listTargets() {
    const hdc = this.resolveHdcPath()
    const result = await run(hdc.path, ['list', 'targets'])
    if (!result.ok) return { ok: false, error: result.stderr || `hdc list targets 失败 (exit ${result.exitCode})` }
    const serials = String(result.stdout || '')
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && line.toLowerCase() !== 'empty' && !/^\[empty\]$/i.test(line))
    return { ok: true, hdc: hdc.path, serials }
  }

  async listDevices() {
    const targets = await this.listTargets()
    if (!targets.ok) return targets
    const devices = targets.serials.map((sn) => {
      const session = this.sessions.get(sn)
      return {
        sn,
        name: sn,
        model: '',
        online: true,
        streaming: !!(session && session.running),
        frames: session ? session.frames : 0,
        width: session && session.size ? session.size.width : 0,
        height: session && session.size ? session.size.height : 0,
      }
    })
    return { ok: true, devices }
  }

  async online(sn) {
    const targets = await this.listTargets()
    if (!targets.ok) return targets
    if (!targets.serials.includes(String(sn || ''))) {
      return { ok: false, error: `设备 ${sn} 不在 hdc 在线列表` }
    }
    return { ok: true, hdc: targets.hdc }
  }

  async capture(sn, hdcPath) {
    const hdc = hdcPath || this.resolveHdcPath().path
    // Do NOT pass -w: on this device it changes only the width and leaves the
    // height untouched, producing a stretched 600x2860 frame instead of the
    // device's native 1272x2860.
    const first = await run(hdc, ['-t', String(sn), 'shell', 'snapshot_display', '-f', REMOTE_FRAME, '-t', 'jpeg'])
    if (!first.ok) return { ok: false, error: first.stderr || first.stdout || `snapshot_display 失败 (exit ${first.exitCode})` }
    const second = await run(hdc, ['-t', String(sn), 'file', 'recv', REMOTE_FRAME, LOCAL_FRAME])
    if (!second.ok) return { ok: false, error: second.stderr || second.stdout || `file recv 失败 (exit ${second.exitCode})` }
    try {
      const bytes = new Uint8Array(readFileSync(LOCAL_FRAME))
      if (bytes[0] !== 0xff || bytes[1] !== 0xd8) return { ok: false, error: '截图不是有效 JPEG' }
      return { ok: true, bytes, size: jpegSize(bytes) }
    } catch (error) {
      return { ok: false, error: `读取截图失败: ${String(error?.message || error)}` }
    }
  }

  async connect(sn) {
    const serial = String(sn || '').trim()
    if (!serial) return { ok: false, error: '缺少设备 SN' }
    const existing = this.sessions.get(serial)
    if (existing && existing.running) {
      return { ok: true, sn: serial, reused: true, width: existing.size && existing.size.width, height: existing.size && existing.size.height }
    }
    const online = await this.online(serial)
    if (!online.ok) return online
    const session = { running: true, frames: 0, bytes: null, size: null, error: '', timer: null }
    this.sessions.set(serial, session)
    const loop = async () => {
      while (session.running) {
        const shot = await this.capture(serial, online.hdc)
        if (!session.running) break
        if (shot.ok) {
          session.bytes = shot.bytes
          session.size = shot.size || session.size
          session.frames += 1
          session.error = ''
        } else {
          session.error = shot.error
        }
        if (session.running) await sleep(150)
      }
    }
    loop().catch((error) => { session.error = String(error?.message || error); session.running = false })
    return { ok: true, sn: serial, mode: 'hdc-polling' }
  }

  disconnect(sn) {
    const serial = String(sn || '').trim()
    const session = this.sessions.get(serial)
    if (!session) return { ok: true, sn: serial, stopped: false }
    killLoop(session)
    this.sessions.delete(serial)
    return { ok: true, sn: serial, stopped: true }
  }

  frame(sn) {
    const session = this.sessions.get(String(sn || ''))
    if (!session || !session.bytes) {
      return { ok: false, error: session ? (session.error || '还在等待第一帧…') : '设备未连接画面' }
    }
    return {
      ok: true,
      sn: String(sn),
      mediaType: 'image/jpeg',
      base64: bytesToBase64(session.bytes),
      bytes: session.bytes.length,
      frames: session.frames,
      width: session.size && session.size.width,
      height: session.size && session.size.height,
      error: session.error || undefined,
    }
  }

  async inputCommand(sn, args) {
    const online = await this.online(sn)
    if (!online.ok) return online
    const serial = String(sn)
    const parts = ['-t', serial, 'shell', 'uitest', 'uiInput']
    const action = String((args && args.action) || '')
    if (action === 'key') {
      const name = String((args && args.name) || '')
      const allowed = { back: 'Back', home: 'Home', power: 'Power' }
      const key = allowed[name]
      if (!key) return { ok: false, error: `不支持的按键: ${name}` }
      const result = await run(online.hdc, parts.concat(['keyEvent', key]))
      return result.ok ? { ok: true, sn: serial, key: name } : { ok: false, error: result.stderr || result.stdout || `按键 ${name} 失败` }
    }
    if (action === 'swipe') {
      const fromX = Number(args.fromX); const fromY = Number(args.fromY)
      const toX = Number(args.toX); const toY = Number(args.toY)
      if ([fromX, fromY, toX, toY].some((value) => !Number.isFinite(value))) return { ok: false, error: '滑动坐标无效' }
      const result = await run(online.hdc, parts.concat(['swipe', String(Math.round(fromX)), String(Math.round(fromY)), String(Math.round(toX)), String(Math.round(toY))]))
      return result.ok ? { ok: true, sn: serial } : { ok: false, error: result.stderr || result.stdout || '滑动失败' }
    }
    if (action === 'touch') {
      const x = Number(args.x); const y = Number(args.y)
      if (!Number.isFinite(x) || !Number.isFinite(y)) return { ok: false, error: '点击坐标无效' }
      const verb = args.long ? 'longClick' : 'click'
      const result = await run(online.hdc, parts.concat([verb, String(Math.round(x)), String(Math.round(y))]))
      return result.ok ? { ok: true, sn: serial, x, y } : { ok: false, error: result.stderr || result.stdout || '点击失败' }
    }
    if (action === 'input') {
      const text = String((args && args.text) || '').trim()
      if (!text) return { ok: false, error: '缺少输入内容' }
      const escaped = text.replace(/'/g, "'\\''")
      const first = await run(online.hdc, parts.concat(['text', "'" + escaped + "'"]))
      if (first.ok) return { ok: true, sn: serial, text }
      const second = await run(online.hdc, ['-t', serial, 'shell', 'uinput', '-T', text])
      if (second.ok) return { ok: true, sn: serial, text }
      return { ok: false, error: first.stderr || second.stderr || first.stdout || second.stdout || '文本注入失败' }
    }
    return { ok: false, error: `未知输入动作: ${action}` }
  }

  dispose() {
    for (const sn of Array.from(this.sessions.keys())) this.disconnect(sn)
  }
}

export default HarmonyMirrorService

import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readFile, rename, stat, unlink, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import {
  classifyBundle,
  extractBundleJson,
  validateBundleName,
  validateSn,
} from './device-service.js'

export const ICON_CACHE_TTL_MS = 3_600_000

const DEFAULT_STORE_ORIGIN = 'https://web-drcn.hispace.dbankcloud.cn'
const MAX_ICON_BYTES = 8 * 1024 * 1024
const MAX_STORE_RESPONSE_BYTES = 4 * 1024 * 1024
const MAX_REDIRECTS = 3
const MAX_REFRESHES = 2
const DEFAULT_TIMEOUT_MS = 12_000
const CONVERT_TIMEOUT_MS = 20_000
const CONVERT_SCRIPT = fileURLToPath(new URL('./icon-convert.py', import.meta.url))

function isObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function message(error) {
  return String(error instanceof Error ? error.message : error || '未知错误').trim().slice(0, 1_000)
}

function randomHex() {
  return randomUUID().replaceAll('-', '')
}

function normalizedIdentity(identity) {
  const normalized = typeof identity === 'string' ? identity.replaceAll('-', '') : ''
  return /^[a-f0-9]{32}$/i.test(normalized) ? normalized.toLowerCase() : randomHex()
}

function isAllowedIconUrl(value) {
  if (typeof value !== 'string') return false
  try {
    const url = new URL(value)
    if (url.protocol !== 'https:' || url.username || url.password || url.port) return false
    if (!/^appimg-[a-z0-9-]+\.dbankcdn\.(?:com|cn)$/i.test(url.hostname)) return false
    if (!url.pathname.startsWith('/application/icon')) return false
    let decodedPath = url.pathname
    try {
      decodedPath = decodeURIComponent(url.pathname)
    } catch {
      return false
    }
    return !/privacy/i.test(decodedPath)
  } catch {
    return false
  }
}

/** Find a matching application's CDN icon anywhere in AppGallery's nested page response. */
export function findStoreIcon(payload, bundleName) {
  if (!validateBundleName(bundleName)) return null
  const pending = [payload]
  const seen = new WeakSet()
  while (pending.length) {
    const node = pending.pop()
    if (!node || typeof node !== 'object') continue
    if (seen.has(node)) continue
    seen.add(node)
    if (!Array.isArray(node)) {
      const objectInfo = isObject(node.objectInfo) ? node.objectInfo : null
      if (node.packageName === bundleName || objectInfo?.packageName === bundleName) {
        for (const candidate of [node.icon, objectInfo?.icon]) {
          if (isAllowedIconUrl(candidate)) return candidate
        }
      }
    }
    const children = Array.isArray(node) ? node : Object.values(node)
    for (let index = children.length - 1; index >= 0; index -= 1) pending.push(children[index])
  }
  return null
}

function responseContentLength(response) {
  const value = Number(response?.headers?.get?.('content-length'))
  return Number.isFinite(value) && value >= 0 ? value : null
}

async function readBinaryBounded(response, maxBytes) {
  const declared = responseContentLength(response)
  if (declared !== null && declared > maxBytes) throw new Error(`图标超过 ${maxBytes} 字节限制`)
  if (response?.body && typeof response.body[Symbol.asyncIterator] === 'function') {
    const chunks = []
    let size = 0
    for await (const chunk of response.body) {
      const buffer = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
      size += buffer.length
      if (size > maxBytes) throw new Error(`图标超过 ${maxBytes} 字节限制`)
      chunks.push(buffer)
    }
    return Buffer.concat(chunks, size)
  }
  if (typeof response?.arrayBuffer !== 'function') throw new Error('图标响应没有可读取的内容')
  const buffer = Buffer.from(await response.arrayBuffer())
  if (buffer.length > maxBytes) throw new Error(`图标超过 ${maxBytes} 字节限制`)
  return buffer
}

async function readJsonBounded(response, maxBytes) {
  if (response?.ok === false || Number(response?.status) >= 400) {
    throw new Error(`AppGallery HTTP ${response?.status || 'error'}`)
  }
  const declared = responseContentLength(response)
  if (declared !== null && declared > maxBytes) throw new Error('AppGallery 响应超过大小限制')
  if (typeof response?.text === 'function') {
    const source = await response.text()
    if (Buffer.byteLength(source) > maxBytes) throw new Error('AppGallery 响应超过大小限制')
    return JSON.parse(source)
  }
  if (typeof response?.json === 'function') return response.json()
  throw new Error('AppGallery 响应不是 JSON')
}

function isWebp(buffer) {
  return buffer.length >= 16
    && buffer.subarray(0, 4).toString('ascii') === 'RIFF'
    && buffer.subarray(8, 12).toString('ascii') === 'WEBP'
}

function isSupportedInput(buffer) {
  const png = buffer.length >= 8 && buffer.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))
  const jpeg = buffer.length >= 3 && buffer[0] === 0xff && buffer[1] === 0xd8 && buffer[2] === 0xff
  return isWebp(buffer) || png || jpeg
}

async function unlinkIfPresent(path) {
  try {
    await unlink(path)
  } catch (error) {
    if (error?.code !== 'ENOENT') {
      // Cleanup is best-effort; the original refresh result is more useful to the caller.
    }
  }
}

function convertWithPython(pythonPath, inputPath, outputPath) {
  return new Promise((resolve, reject) => {
    execFile(pythonPath, [CONVERT_SCRIPT, inputPath, outputPath], {
      timeout: CONVERT_TIMEOUT_MS,
      maxBuffer: 1024 * 1024,
      windowsHide: true,
      shell: false,
    }, (error, stdout, stderr) => {
      if (error) reject(new Error(message(stderr || error.message || stdout)))
      else resolve()
    })
  })
}

export class HarmonyIconService {
  constructor(deviceService, options = {}) {
    this.deviceService = deviceService
    this.now = options.now || Date.now
    this.storeOrigin = String(options.storeOrigin || DEFAULT_STORE_ORIGIN).replace(/\/+$/, '')
    this.identity = normalizedIdentity(options.identity)
    this.fetchImpl = options.fetchImpl || ((...args) => globalThis.fetch(...args))
    this.timeoutMs = options.timeoutMs || DEFAULT_TIMEOUT_MS
    this.maxIconBytes = options.maxIconBytes || MAX_ICON_BYTES
    this.dshHome = options.dshHome || process.env.DSH_HOME || join(homedir(), '.dsh')
    this.cacheDir = options.cacheDir || join(this.dshHome, 'cache', 'harmony-workbench', 'icons')
    this.inflight = new Map()
    this.activeRefreshes = 0
    this.refreshWaiters = []

    const runtimePython = join(this.dshHome, 'dsh-runtimes', 'dsh-primary-runtime', 'dependencies', 'python', 'bin', 'python3')
    const configuredPython = options.pythonPath
      || options.config?.DSH_PYTHON
      || deviceService?.config?.DSH_PYTHON
      || process.env.DSH_PYTHON
    this.pythonPath = configuredPython || (existsSync(runtimePython) ? runtimePython : 'python3')
    this.convertImpl = options.convertImpl || ((input, output) => convertWithPython(this.pythonPath, input, output))
  }

  async _withTimeout(work) {
    const controller = new AbortController()
    let timer
    const timeout = new Promise((_, reject) => {
      timer = setTimeout(() => {
        controller.abort()
        reject(new Error(`图标网络请求超过 ${this.timeoutMs}ms 超时限制`))
      }, this.timeoutMs)
    })
    try {
      return await Promise.race([work(controller.signal), timeout])
    } finally {
      clearTimeout(timer)
    }
  }

  async _fetchJson(path, options) {
    return this._withTimeout(async (signal) => {
      const response = await this.fetchImpl(`${this.storeOrigin}${path}`, {
        ...options,
        redirect: 'error',
        signal,
      })
      return readJsonBounded(response, MAX_STORE_RESPONSE_BYTES)
    })
  }

  async _findStoreIcon(bundleName, appIdentifier) {
    const jwt = await this._fetchJson('/webedge/getInterfaceCode', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'Interface-Code': `null_${this.now()}`,
        'Identity-Id': this.identity,
      },
      body: '{}',
    })
    if (typeof jwt !== 'string' || !jwt.trim()) throw new Error('AppGallery getInterfaceCode 未返回 JWT 字符串')

    const page = await this._fetchJson('/harmony/page-detail', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'Interface-Code': `${jwt.trim()}_${this.now()}`,
        'Identity-Id': this.identity,
        'Net-Msg-Id': randomHex(),
      },
      body: JSON.stringify({
        pageNum: 1,
        pageSize: 100,
        pageId: `webAgAppDetail|C${appIdentifier}`,
        clientPackage: 'com.huawei.hmsapp.appgallery',
        accountZone: 'CN',
      }),
    })
    if (!isObject(page) || page.rtnCode !== 0) {
      throw new Error(`AppGallery page-detail 失败: ${message(page?.message || page?.msg || page?.rtnCode || '未知响应')}`)
    }
    const icon = findStoreIcon(page, bundleName)
    if (!icon) throw new Error(`AppGallery 未找到 ${bundleName} 的合法应用图标`)
    return icon
  }

  async _lookupIcon(sn, bundleName) {
    const dumped = await this.deviceService._run(['-t', sn, 'shell', 'bm', 'dump', '-n', bundleName])
    if (!dumped?.ok) throw new Error(message(dumped?.stderr || dumped?.error || '无法读取应用 bundle 信息'))
    const root = extractBundleJson(dumped.stdout)
    const info = isObject(root?.bundleInfo) ? root.bundleInfo : root
    const appIdentifier = info?.appIdentifier
      ?? info?.applicationInfo?.appIdentifier
      ?? root?.appIdentifier
      ?? root?.applicationInfo?.appIdentifier
    if ((typeof appIdentifier !== 'string' && typeof appIdentifier !== 'number') || !String(appIdentifier).trim()) {
      throw new Error(`应用 ${bundleName} 的 bm dump 中没有 appIdentifier`)
    }
    return this._findStoreIcon(bundleName, String(appIdentifier).trim())
  }

  async _download(iconUrl) {
    return this._withTimeout(async (signal) => {
      let current = iconUrl
      for (let redirects = 0; ; redirects += 1) {
        if (!isAllowedIconUrl(current)) throw new Error('图标 URL 或重定向目标不受信任')
        const response = await this.fetchImpl(current, {
          method: 'GET',
          headers: { accept: 'image/webp,image/png,image/jpeg' },
          redirect: 'manual',
          signal,
        })
        const status = Number(response?.status)
        if ([301, 302, 303, 307, 308].includes(status)) {
          if (redirects >= MAX_REDIRECTS) throw new Error('图标下载重定向次数超过限制')
          const location = response?.headers?.get?.('location')
          if (!location) throw new Error('图标重定向缺少 Location')
          current = new URL(location, current).toString()
          try { await response.body?.cancel?.() } catch { /* no body to discard */ }
          continue
        }
        if (response?.ok === false || status >= 400) throw new Error(`图标下载 HTTP ${status || 'error'}`)
        const bytes = await readBinaryBounded(response, this.maxIconBytes)
        if (!isSupportedInput(bytes)) throw new Error('图标下载内容不是有效的 WebP/PNG/JPEG')
        return bytes
      }
    })
  }

  async _refresh(sn, bundleName, filePath) {
    const iconUrl = await this._lookupIcon(sn, bundleName)
    const input = await this._download(iconUrl)
    await mkdir(this.cacheDir, { recursive: true })
    const token = `${process.pid}-${randomUUID()}`
    const inputPath = join(this.cacheDir, `.${bundleName}.${token}.download`)
    const outputPath = join(this.cacheDir, `.${bundleName}.${token}.webp`)
    let renamed = false
    try {
      await writeFile(inputPath, input, { flag: 'wx' })
      await this.convertImpl(inputPath, outputPath)
      const converted = await readFile(outputPath)
      if (!isWebp(converted)) throw new Error('转换器输出不是有效 WebP')
      await rename(outputPath, filePath)
      renamed = true
    } finally {
      await unlinkIfPresent(inputPath)
      if (!renamed) await unlinkIfPresent(outputPath)
    }
  }

  async _cacheState(filePath) {
    try {
      const info = await stat(filePath)
      const exists = info.isFile() && info.size > 0
      return {
        exists,
        fresh: exists && this.now() - info.mtimeMs < ICON_CACHE_TTL_MS,
      }
    } catch {
      return { exists: false, fresh: false }
    }
  }

  async _acquireRefresh() {
    if (this.activeRefreshes < MAX_REFRESHES) {
      this.activeRefreshes += 1
      return
    }
    await new Promise((resolve) => this.refreshWaiters.push(resolve))
  }

  _releaseRefresh() {
    const next = this.refreshWaiters.shift()
    if (next) {
      // Transfer this slot directly; activeRefreshes stays unchanged.
      next()
    } else {
      this.activeRefreshes -= 1
    }
  }

  async _getIcon(sn, bundleName, filePath) {
    let cached = await this._cacheState(filePath)
    if (cached.fresh) return { ok: true, filePath, cache: 'hit', source: 'appgallery' }

    await this._acquireRefresh()
    try {
      cached = await this._cacheState(filePath)
      if (cached.fresh) return { ok: true, filePath, cache: 'hit', source: 'appgallery' }
      try {
        await this._refresh(sn, bundleName, filePath)
        return { ok: true, filePath, cache: 'miss', source: 'appgallery' }
      } catch (error) {
        const warning = message(error)
        if (cached.exists) {
          return { ok: true, filePath, cache: 'stale', source: 'appgallery', warning }
        }
        return { ok: false, error: warning || '图标获取失败' }
      }
    } finally {
      this._releaseRefresh()
    }
  }

  async getIcon({ sn, bundleName } = {}) {
    if (!validateSn(sn)) return { ok: false, error: '无效的设备序列号 sn' }
    if (!validateBundleName(bundleName)) return { ok: false, error: '无效的 bundleName' }
    if (classifyBundle(bundleName) !== 'user') return { ok: false, error: '仅为用户应用提供商店图标' }
    const filePath = join(this.cacheDir, `${bundleName}.webp`)
    const existing = this.inflight.get(bundleName)
    if (existing) return existing

    const operation = this._getIcon(sn, bundleName, filePath)
    this.inflight.set(bundleName, operation)
    try {
      return await operation
    } finally {
      if (this.inflight.get(bundleName) === operation) this.inflight.delete(bundleName)
    }
  }
}

function sendIconJson(req, res, status, payload) {
  const body = Buffer.from(JSON.stringify(payload))
  res.statusCode = status
  res.setHeader('Content-Type', 'application/json; charset=utf-8')
  res.setHeader('Content-Length', body.length)
  res.setHeader('Cache-Control', 'no-store')
  res.end(req.method === 'HEAD' ? undefined : body)
}

export function createIconHttpHandler(service) {
  return async function harmonyWorkbenchIcon(req, res) {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.setHeader('Allow', 'GET, HEAD')
      sendIconJson(req, res, 405, { ok: false, error: '仅支持 GET/HEAD' })
      return
    }
    try {
      const url = new URL(req.url, 'http://localhost')
      if (url.pathname !== '/harmony-workbench/icon') {
        sendIconJson(req, res, 404, { ok: false, error: '图标路径不存在' })
        return
      }
      const result = await service.getIcon({
        sn: url.searchParams.get('sn') || '',
        bundleName: url.searchParams.get('bundleName') || '',
      })
      if (!result.ok) {
        sendIconJson(req, res, 404, { ok: false, error: message(result.error) })
        return
      }
      const bytes = await readFile(result.filePath)
      res.statusCode = 200
      res.setHeader('Content-Type', 'image/webp')
      res.setHeader('Content-Length', bytes.length)
      res.setHeader('Cache-Control', 'public,max-age=3600')
      res.setHeader('X-Icon-Cache', result.cache)
      res.end(req.method === 'HEAD' ? undefined : bytes)
    } catch (error) {
      sendIconJson(req, res, 404, { ok: false, error: message(error) })
    }
  }
}

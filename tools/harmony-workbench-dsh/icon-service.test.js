import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, mkdir, readFile, readdir, rm, utimes, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import {
  HarmonyIconService,
  ICON_CACHE_TTL_MS,
  createIconHttpHandler,
  findStoreIcon,
} from './icon-service.js'

const SN = '10.0.0.140:37269'
const BUNDLE = 'com.example.demo'
const IDENTIFIER = '6917584298213571235'
const IDENTITY = 'a'.repeat(32)
const ICON_URL = 'https://appimg-drcn.dbankcdn.com/application/icon144/phone/f6f670fb71124d6ea1a72b1df74be864.webp'
const NOW = 1_700_000_000_000

function webp(marker = 1) {
  const bytes = Buffer.alloc(20)
  bytes.write('RIFF', 0)
  bytes.writeUInt32LE(12, 4)
  bytes.write('WEBP', 8)
  bytes.write('VP8 ', 12)
  bytes[19] = marker
  return bytes
}

function jsonResponse(value) {
  return new Response(JSON.stringify(value), {
    status: 200,
    headers: { 'content-type': 'application/json' },
  })
}

function imageResponse(bytes, headers = {}) {
  return new Response(bytes, { status: 200, headers })
}

async function temporaryCache(t) {
  const directory = await mkdtemp(join(tmpdir(), 'harmony-icon-service-'))
  t.after(async () => {
    await rm(directory, { recursive: true, force: true })
  })
  return directory
}

function deviceMock(identifier = IDENTIFIER) {
  const calls = []
  return {
    calls,
    config: {},
    async _run(args) {
      calls.push(args)
      return {
        ok: true,
        stdout: `bundle:\n${JSON.stringify({ appIdentifier: identifier })}`,
        stderr: '',
      }
    },
  }
}

function storeFetchMock({ bundleName = BUNDLE, iconUrl = ICON_URL, iconBytes = webp() } = {}) {
  const calls = []
  const fetchImpl = async (url, options) => {
    calls.push({ url, options })
    if (url.endsWith('/webedge/getInterfaceCode')) return jsonResponse('jwt-token')
    if (url.endsWith('/harmony/page-detail')) {
      return jsonResponse({
        rtnCode: 0,
        data: { items: [{ packageName: bundleName, objectInfo: { icon: iconUrl } }] },
      })
    }
    if (url === iconUrl) return imageResponse(iconBytes)
    throw new Error(`unexpected mock fetch: ${url}`)
  }
  return { calls, fetchImpl }
}

function converterMock(marker = 9, onConvert = () => {}) {
  return async (inputPath, outputPath) => {
    await onConvert(inputPath, outputPath)
    assert.ok((await readFile(inputPath)).length > 0)
    await writeFile(outputPath, webp(marker))
  }
}

async function seedCache(cacheDir, bundleName, marker, mtimeMs) {
  await mkdir(cacheDir, { recursive: true })
  const filePath = join(cacheDir, `${bundleName}.webp`)
  await writeFile(filePath, webp(marker))
  await utimes(filePath, mtimeMs / 1000, mtimeMs / 1000)
  return filePath
}

test('getIcon follows the strict AppGallery flow, converts atomically and keys cache by bundle only', async (t) => {
  const cacheDir = await temporaryCache(t)
  const device = deviceMock()
  const store = storeFetchMock()
  let conversions = 0
  const service = new HarmonyIconService(device, {
    cacheDir,
    fetchImpl: store.fetchImpl,
    convertImpl: converterMock(7, () => { conversions += 1 }),
    now: () => NOW,
    identity: IDENTITY,
  })

  const result = await service.getIcon({ sn: SN, bundleName: BUNDLE })
  const expectedPath = join(cacheDir, `${BUNDLE}.webp`)
  assert.deepEqual(result, { ok: true, filePath: expectedPath, cache: 'miss', source: 'appgallery' })
  assert.equal(expectedPath.includes(SN), false)
  assert.deepEqual(device.calls, [['-t', SN, 'shell', 'bm', 'dump', '-n', BUNDLE]])
  assert.equal(conversions, 1)
  assert.deepEqual(await readdir(cacheDir), [`${BUNDLE}.webp`])
  assert.deepEqual(await readFile(expectedPath), webp(7))

  assert.equal(store.calls.length, 3)
  const interfaceCall = store.calls[0]
  assert.equal(interfaceCall.url, 'https://web-drcn.hispace.dbankcloud.cn/webedge/getInterfaceCode')
  assert.equal(interfaceCall.options.method, 'POST')
  assert.equal(interfaceCall.options.body, '{}')
  assert.equal(interfaceCall.options.headers['content-type'], 'application/json')
  assert.equal(interfaceCall.options.headers['Interface-Code'], `null_${NOW}`)
  assert.equal(interfaceCall.options.headers['Identity-Id'], IDENTITY)

  const pageCall = store.calls[1]
  assert.equal(pageCall.url, 'https://web-drcn.hispace.dbankcloud.cn/harmony/page-detail')
  assert.equal(pageCall.options.method, 'POST')
  assert.equal(pageCall.options.headers['Interface-Code'], `jwt-token_${NOW}`)
  assert.equal(pageCall.options.headers['Identity-Id'], IDENTITY)
  assert.match(pageCall.options.headers['Net-Msg-Id'], /^[a-f0-9]{32}$/)
  assert.notEqual(pageCall.options.headers['Net-Msg-Id'], IDENTITY)
  assert.deepEqual(JSON.parse(pageCall.options.body), {
    pageNum: 1,
    pageSize: 100,
    pageId: `webAgAppDetail|C${IDENTIFIER}`,
    clientPackage: 'com.huawei.hmsapp.appgallery',
    accountZone: 'CN',
  })
  assert.equal(store.calls[2].options.redirect, 'manual')

  const hit = await service.getIcon({ sn: 'another-device', bundleName: BUNDLE })
  assert.equal(hit.cache, 'hit')
  assert.equal(hit.filePath, expectedPath)
  assert.equal(device.calls.length, 1)
  assert.equal(store.calls.length, 3)
  assert.equal(conversions, 1)
})

test('fresh TTL hit performs no device, network or converter work', async (t) => {
  const cacheDir = await temporaryCache(t)
  const filePath = await seedCache(cacheDir, BUNDLE, 2, NOW)
  let calls = 0
  const service = new HarmonyIconService({
    async _run() { calls += 1; throw new Error('must not read device') },
  }, {
    cacheDir,
    now: () => NOW + ICON_CACHE_TTL_MS - 1,
    fetchImpl: async () => { calls += 1; throw new Error('must not fetch') },
    convertImpl: async () => { calls += 1 },
  })
  const result = await service.getIcon({ sn: SN, bundleName: BUNDLE })
  assert.deepEqual(result, { ok: true, filePath, cache: 'hit', source: 'appgallery' })
  assert.equal(calls, 0)
})

test('stale cache refreshes to a new WebP and reports miss', async (t) => {
  const cacheDir = await temporaryCache(t)
  const filePath = await seedCache(cacheDir, BUNDLE, 2, NOW - ICON_CACHE_TTL_MS - 1)
  const store = storeFetchMock()
  const service = new HarmonyIconService(deviceMock(), {
    cacheDir,
    now: () => NOW,
    fetchImpl: store.fetchImpl,
    convertImpl: converterMock(8),
    identity: IDENTITY,
  })
  const result = await service.getIcon({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, true)
  assert.equal(result.cache, 'miss')
  assert.deepEqual(await readFile(filePath), webp(8))
})

test('refresh failure falls back to stale with warning, or returns error without stale', async (t) => {
  const cacheDir = await temporaryCache(t)
  const filePath = await seedCache(cacheDir, BUNDLE, 3, NOW - ICON_CACHE_TTL_MS - 1)
  const service = new HarmonyIconService(deviceMock(), {
    cacheDir,
    now: () => NOW,
    fetchImpl: async () => { throw new Error('store unavailable') },
    convertImpl: converterMock(),
    identity: IDENTITY,
  })
  const stale = await service.getIcon({ sn: SN, bundleName: BUNDLE })
  assert.equal(stale.ok, true)
  assert.equal(stale.cache, 'stale')
  assert.equal(stale.source, 'appgallery')
  assert.match(stale.warning, /store unavailable/)
  assert.deepEqual(await readFile(filePath), webp(3))

  const missing = await service.getIcon({ sn: SN, bundleName: 'com.example.missing' })
  assert.equal(missing.ok, false)
  assert.match(missing.error, /store unavailable/)
})

test('same-bundle in-flight refresh is deduplicated across different device serial numbers', async (t) => {
  const cacheDir = await temporaryCache(t)
  const device = deviceMock()
  const store = storeFetchMock()
  let conversions = 0
  let notifyStarted
  let release
  const started = new Promise((resolve) => { notifyStarted = resolve })
  const gate = new Promise((resolve) => { release = resolve })
  const service = new HarmonyIconService(device, {
    cacheDir,
    fetchImpl: store.fetchImpl,
    convertImpl: converterMock(4, async () => {
      conversions += 1
      notifyStarted()
      await gate
    }),
    now: () => NOW,
    identity: IDENTITY,
  })

  const first = service.getIcon({ sn: SN, bundleName: BUNDLE })
  await started
  const second = service.getIcon({ sn: 'different-sn', bundleName: BUNDLE })
  release()
  const [one, two] = await Promise.all([first, second])
  assert.equal(one.cache, 'miss')
  assert.deepEqual(two, one)
  assert.equal(device.calls.length, 1)
  assert.equal(store.calls.length, 3)
  assert.equal(conversions, 1)
})

test('different bundles allow at most two simultaneous refreshes', async (t) => {
  const cacheDir = await temporaryCache(t)
  const service = new HarmonyIconService(deviceMock(), {
    cacheDir,
    fetchImpl: async () => { throw new Error('network bypassed') },
    convertImpl: converterMock(),
  })
  service._lookupIcon = async () => ICON_URL
  service._download = async () => webp()
  let active = 0
  let maximum = 0
  service.convertImpl = async (inputPath, outputPath) => {
    active += 1
    maximum = Math.max(maximum, active)
    await new Promise((resolve) => setTimeout(resolve, 15))
    await writeFile(outputPath, webp(5))
    active -= 1
  }
  const results = await Promise.all([
    'com.example.one', 'com.example.two', 'com.example.three',
  ].map((bundleName) => service.getIcon({ sn: SN, bundleName })))
  assert.ok(results.every((result) => result.ok && result.cache === 'miss'))
  assert.equal(maximum, 2)
  assert.equal(service.activeRefreshes, 0)
  assert.equal(service.refreshWaiters.length, 0)
})

test('findStoreIcon recursively accepts objectInfo.icon and rejects insecure, privacy and wrong-host URLs', () => {
  const payload = {
    items: [
      { packageName: BUNDLE, icon: ICON_URL.replace('https:', 'http:') },
      { packageName: BUNDLE, icon: 'https://appimg-drcn.dbankcdn.com/application/icon144/privacy/app.webp' },
      { packageName: BUNDLE, icon: 'https://evil.example/application/icon144/app.webp' },
      { packageName: 'com.example.other', icon: ICON_URL },
      { objectInfo: { packageName: BUNDLE, icon: ICON_URL } },
    ],
  }
  assert.equal(findStoreIcon(payload, BUNDLE), ICON_URL)
  assert.equal(findStoreIcon({ packageName: BUNDLE, icon: 'https://appimg-drcn.dbankcdn.com/application/icon144/app.webp' }, BUNDLE), 'https://appimg-drcn.dbankcdn.com/application/icon144/app.webp')
  assert.equal(findStoreIcon({ items: [] }, BUNDLE), null)
})

test('download rejects an untrusted redirect target without creating a cache file', async (t) => {
  const cacheDir = await temporaryCache(t)
  const store = storeFetchMock()
  const originalFetch = store.fetchImpl
  store.fetchImpl = async (url, options) => {
    if (url === ICON_URL) {
      return new Response(null, {
        status: 302,
        headers: { location: 'https://evil.example/application/icon144/app.webp' },
      })
    }
    return originalFetch(url, options)
  }
  const service = new HarmonyIconService(deviceMock(), {
    cacheDir,
    fetchImpl: store.fetchImpl,
    convertImpl: converterMock(),
    identity: IDENTITY,
  })
  const result = await service.getIcon({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, false)
  assert.match(result.error, /不受信任/)
  assert.deepEqual(await readdir(cacheDir), [])
})

test('download enforces byte and timeout limits', async (t) => {
  const cacheDir = await temporaryCache(t)
  const oversized = storeFetchMock()
  const originalFetch = oversized.fetchImpl
  oversized.fetchImpl = async (url, options) => {
    if (url === ICON_URL) return imageResponse(webp(), { 'content-length': '100' })
    return originalFetch(url, options)
  }
  const limited = new HarmonyIconService(deviceMock(), {
    cacheDir,
    fetchImpl: oversized.fetchImpl,
    convertImpl: converterMock(),
    maxIconBytes: 50,
    identity: IDENTITY,
  })
  const tooLarge = await limited.getIcon({ sn: SN, bundleName: BUNDLE })
  assert.equal(tooLarge.ok, false)
  assert.match(tooLarge.error, /大小|字节限制/)

  const timed = new HarmonyIconService(deviceMock(), {
    cacheDir,
    fetchImpl: async () => new Promise(() => {}),
    convertImpl: converterMock(),
    timeoutMs: 10,
    identity: IDENTITY,
  })
  const timeout = await timed.getIcon({ sn: SN, bundleName: 'com.example.timeout' })
  assert.equal(timeout.ok, false)
  assert.match(timeout.error, /超时/)
})

test('invalid identifiers and non-user applications are rejected before device access', async () => {
  let calls = 0
  const service = new HarmonyIconService({
    async _run() { calls += 1 },
  }, {
    fetchImpl: async () => { calls += 1 },
    convertImpl: async () => { calls += 1 },
  })
  assert.equal((await service.getIcon({ sn: 'bad;sn', bundleName: BUNDLE })).ok, false)
  assert.equal((await service.getIcon({ sn: SN, bundleName: 'bad;bundle' })).ok, false)
  assert.equal((await service.getIcon({ sn: SN, bundleName: 'com.huawei.system' })).ok, false)
  assert.equal(calls, 0)
})

function mockResponse() {
  return {
    statusCode: 0,
    headers: {},
    body: undefined,
    setHeader(name, value) { this.headers[name] = value },
    end(body) { this.body = body },
  }
}

test('HTTP GET/HEAD serve WebP with cache headers and failures are 404 no-store JSON', async (t) => {
  const cacheDir = await temporaryCache(t)
  const filePath = join(cacheDir, 'icon.webp')
  await writeFile(filePath, webp(6))
  let requested
  const service = {
    async getIcon(args) {
      requested = args
      return { ok: true, filePath, cache: 'hit', source: 'appgallery' }
    },
  }
  const handler = createIconHttpHandler(service)
  const req = { method: 'GET', url: `/harmony-workbench/icon?sn=${encodeURIComponent(SN)}&bundleName=${BUNDLE}` }
  const res = mockResponse()
  await handler(req, res)
  assert.deepEqual(requested, { sn: SN, bundleName: BUNDLE })
  assert.equal(res.statusCode, 200)
  assert.equal(res.headers['Content-Type'], 'image/webp')
  assert.equal(res.headers['Content-Length'], webp(6).length)
  assert.equal(res.headers['Cache-Control'], 'public,max-age=3600')
  assert.equal(res.headers['X-Icon-Cache'], 'hit')
  assert.deepEqual(res.body, webp(6))

  const head = mockResponse()
  await handler({ ...req, method: 'HEAD' }, head)
  assert.equal(head.statusCode, 200)
  assert.equal(head.headers['Content-Length'], webp(6).length)
  assert.equal(head.body, undefined)

  const failure = createIconHttpHandler({ async getIcon() { return { ok: false, error: 'not found' } } })
  const missing = mockResponse()
  await failure(req, missing)
  assert.equal(missing.statusCode, 404)
  assert.equal(missing.headers['Cache-Control'], 'no-store')
  assert.deepEqual(JSON.parse(missing.body.toString()), { ok: false, error: 'not found' })
})

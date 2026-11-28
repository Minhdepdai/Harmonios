import test from 'node:test'
import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'

import {
  HarmonyDeviceService,
  classifyBundle,
  extractBundleJson,
  parseBundleList,
  parseTargets,
  selectMainAbility,
} from './device-service.js'
import plugin, { createHarmonyWorkbenchTool, createRpcHandler } from './index.js'
import { HarmonyMirrorService } from './mirror-service.js'

const SN = '10.0.0.140:37269'
const HDC = '/mock/hdc'
const BUNDLE = 'com.example.demo'

function success(stdout = '', stderr = '') {
  return { ok: true, stdout, stderr, exitCode: 0 }
}

function failure(error = 'failed', stderr = '') {
  return { ok: false, stdout: '', stderr, error, exitCode: 1 }
}

function demoBundle(abilityOverrides = {}) {
  return {
    versionName: '1.2.3',
    applicationInfo: {
      label: '示例应用',
      isSystemApp: false,
      removable: true,
    },
    hapModuleInfos: [
      {
        name: 'disabled',
        abilityInfos: [{
          name: 'DisabledHomeAbility',
          enabled: false,
          visible: true,
          skills: [{ actions: ['action.system.home'] }],
        }],
      },
      {
        name: 'hidden',
        abilityInfos: [{
          name: 'InvisibleHomeAbility',
          enabled: true,
          visible: false,
          skills: [{ entities: ['entity.system.home'] }],
        }],
      },
      {
        name: 'entry',
        mainElementName: 'DeclaredMainAbility',
        abilityInfos: [{
          name: 'EntryAbility',
          enabled: true,
          visible: true,
          skills: [{ actions: ['action.system.home'], entities: ['entity.system.home'] }],
          ...abilityOverrides,
        }],
      },
    ],
  }
}

function dumpOutput(bundle = demoBundle()) {
  return `bundle:\n${JSON.stringify(bundle)}\n`
}

test('parseTargets parses list targets -v, infers transport, deduplicates and ignores Empty', () => {
  assert.deepEqual(parseTargets(`
Empty
[Empty]
${SN}\tTCP\tConnected\tlocalhost\thdc
USB-123\tUSB\tConnected
${SN}\tTCP\tConnected
List targets:
`), [
    { sn: SN, transport: 'TCP' },
    { sn: 'USB-123', transport: 'USB' },
  ])
  assert.deepEqual(parseTargets(`Empty\n${SN}\n emulator-5554 \n`), [
    { sn: SN, transport: 'TCP' },
    { sn: 'emulator-5554', transport: 'USB' },
  ])
})

test('listDevices reads product name/model/software version and supplies command bounds', async () => {
  const calls = []
  const service = new HarmonyDeviceService({ hdcPath: HDC }, {
    runner: async (hdc, args, options) => {
      calls.push({ hdc, args, options })
      if (args.join(' ') === 'list targets -v') return success(`${SN}\tTCP\tConnected\n`)
      assert.deepEqual(args.slice(0, 3), ['-t', SN, 'shell'])
      const key = args.at(-1)
      if (key === 'const.product.name') return success('Mate Test\n')
      if (key === 'const.product.model') return success('ALN-TEST\n')
      if (key === 'const.product.software.version') return success('HarmonyOS 5.0.0\n')
      throw new Error(`unexpected command: ${args.join(' ')}`)
    },
  })
  const result = await service.listDevices()
  assert.equal(result.ok, true)
  assert.equal(result.hdcPath, HDC)
  assert.deepEqual(result.devices, [{
    sn: SN,
    name: 'Mate Test',
    model: 'ALN-TEST',
    version: 'HarmonyOS 5.0.0',
    transport: 'TCP',
  }])
  assert.equal(calls.length, 4)
  for (const call of calls) {
    assert.equal(call.hdc, HDC)
    assert.ok(call.options.timeout > 0)
    assert.ok(call.options.maxBuffer > 0)
  }
})

test('listDevices falls back to plain targets and sn when metadata cannot be read', async () => {
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    if (args.join(' ') === 'list targets -v') return failure('unsupported -v')
    if (args.join(' ') === 'list targets') return success('Empty\nDEVICE42\n')
    return failure('param unavailable')
  })
  const result = await service.listDevices()
  assert.equal(result.ok, true)
  assert.deepEqual(result.devices, [{
    sn: 'DEVICE42', name: 'DEVICE42', model: 'DEVICE42', version: '', transport: 'USB',
  }])
})

test('parseBundleList accepts bm output and bundleName prefixes', () => {
  assert.deepEqual(parseBundleList(`
bundleName: com.example.one
com.example.two
not a bundle
Empty
com.example.two
`), ['com.example.one', 'com.example.two'])
  assert.equal(classifyBundle('com.huawei.settings'), 'system')
  assert.equal(classifyBundle('com.ohos.settings'), 'system')
  assert.equal(classifyBundle('ohos.bundle'), 'system')
  assert.equal(classifyBundle('com.atomicservice.123'), 'atomic')
  assert.equal(classifyBundle('com.example.app'), 'user')
})

test('listApps excludes system/atomic by default, resolves labels concurrently and tolerates label failures', async () => {
  const calls = []
  let activeLabels = 0
  let maxActiveLabels = 0
  const service = new HarmonyDeviceService({ hdcPath: HDC }, {
    labelConcurrency: 2,
    runner: async (hdc, args) => {
      calls.push(args)
      if (args.at(-1) === '-a') {
        return success([
          'com.example.alpha',
          'com.example.beta',
          'bundleName: com.example.gamma',
          'com.huawei.system',
          'com.ohos.settings',
          'ohos.framework',
          'com.atomicservice.123',
          'com.example.alpha',
        ].join('\n'))
      }
      const bundleName = args.at(-2)
      activeLabels += 1
      maxActiveLabels = Math.max(maxActiveLabels, activeLabels)
      await new Promise((resolve) => setTimeout(resolve, 2))
      activeLabels -= 1
      if (bundleName === 'com.example.alpha') return success('label: Alpha 测试\n')
      if (bundleName === 'com.example.gamma') {
        return success('bundle:\n{"applicationInfo":{"label":"$string:app_name"},"versionName":"2.0"}')
      }
      return failure('label denied')
    },
  })

  const users = await service.listApps({ sn: SN })
  assert.equal(users.ok, true)
  assert.equal(users.total, 3)
  assert.deepEqual(users.apps, [
    { bundleName: 'com.example.alpha', kind: 'user', label: 'Alpha 测试' },
    { bundleName: 'com.example.beta', kind: 'user', label: 'beta' },
    { bundleName: 'com.example.gamma', kind: 'user', label: 'gamma', versionName: '2.0' },
  ])
  assert.ok(maxActiveLabels <= 2)
  assert.equal(calls.filter((args) => args.at(-1) === '-l').length, 3)

  const all = await service.listApps({ sn: SN, includeSystem: true, limit: 2 })
  assert.equal(all.ok, true)
  assert.equal(all.total, 7)
  assert.equal(all.apps.length, 2)
  const queried = await service.listApps({ sn: SN, query: 'alpha 测试' })
  assert.equal(queried.total, 1)
  assert.equal(queried.apps[0].bundleName, 'com.example.alpha')
  const unlimited = await service.listApps({ sn: SN, includeSystem: true })
  assert.equal(unlimited.apps.length, 7)
})

test('extractBundleJson handles bm prefix/suffix, log braces and braces inside strings', () => {
  const bundle = demoBundle()
  bundle.applicationInfo.description = 'literal } and { braces, plus \\"quotes\\"'
  const parsed = extractBundleJson(`log {not json}\nbundle:\n${JSON.stringify(bundle)}\ncompleted`)
  assert.equal(parsed.versionName, '1.2.3')
  assert.equal(parsed.applicationInfo.description, bundle.applicationInfo.description)
  assert.equal(extractBundleJson('no json here'), null)
})

test('selectMainAbility prioritizes enabled visible home abilities, then declared main', () => {
  const selected = selectMainAbility(demoBundle())
  assert.deepEqual(selected, { abilityName: 'EntryAbility', moduleName: 'entry' })

  const declared = demoBundle()
  declared.hapModuleInfos = [{
    name: 'entry',
    mainElementName: 'DeclaredMainAbility',
    abilityInfos: [
      { name: 'FirstVisibleAbility', enabled: true, visible: true },
      { name: 'DeclaredMainAbility', enabled: true, visible: true },
    ],
  }]
  assert.deepEqual(selectMainAbility(declared), {
    abilityName: 'DeclaredMainAbility', moduleName: 'entry',
  })
})

test('getAppDetails parses bundle JSON and overrides resource label/version with bm -l values', async () => {
  const calls = []
  const bundle = demoBundle()
  bundle.applicationInfo.label = '$string:app_name'
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    calls.push(args)
    if (args.at(-1) === '-l') {
      return success('bundle:\n{"applicationInfo":{"label":"详情中文名"},"versionName":"4.5.6"}')
    }
    assert.deepEqual(args, ['-t', SN, 'shell', 'bm', 'dump', '-n', BUNDLE])
    return success(`log {ignore}\n${dumpOutput(bundle)}trailer`)
  })
  const result = await service.getAppDetails({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, true)
  assert.deepEqual(result.app, {
    bundleName: BUNDLE,
    label: '详情中文名',
    kind: 'user',
    versionName: '4.5.6',
    abilityName: 'EntryAbility',
    moduleName: 'entry',
    isSystemApp: false,
    removable: true,
  })
  assert.deepEqual(calls[1], ['-t', SN, 'shell', 'bm', 'dump', '-n', BUNDLE, '-l'])
})

test('getAppDetails keeps dump label/version when the separate label query fails', async () => {
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    if (args.at(-1) === '-l') return failure('label unavailable')
    return success(dumpOutput())
  })
  const result = await service.getAppDetails({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, true)
  assert.equal(result.app.label, '示例应用')
  assert.equal(result.app.versionName, '1.2.3')
})

test('invalid sn, bundleName, query and limits fail before invoking hdc', async () => {
  let calls = 0
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async () => {
    calls += 1
    return success('')
  })
  assert.equal((await service.listApps({ sn: `${SN};reboot` })).ok, false)
  assert.equal((await service.getAppDetails({ sn: SN, bundleName: 'com.example;aa' })).ok, false)
  assert.equal((await service.launchApp({ sn: SN, bundleName: '$(reboot)' })).ok, false)
  assert.equal((await service.listApps({ sn: SN, query: {} })).ok, false)
  assert.equal((await service.listApps({ sn: SN, limit: 0 })).ok, false)
  assert.equal((await service.listApps({ sn: SN, limit: 501 })).ok, false)
  assert.equal((await service.listApps({ sn: SN, limit: 1.5 })).ok, false)
  assert.equal(calls, 0)
})

test('launchApp gets details first and passes bundle/ability/module as separate aa arguments', async () => {
  const calls = []
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    calls.push(args)
    if (args.includes('bm')) return success(dumpOutput())
    assert.deepEqual(args, [
      '-t', SN, 'shell', 'aa', 'start',
      '-b', BUNDLE, '-a', 'EntryAbility', '-m', 'entry',
    ])
    return success('start ability successfully.')
  })
  const result = await service.launchApp({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, true)
  assert.equal(result.app.abilityName, 'EntryAbility')
  assert.equal(result.output, 'start ability successfully.')
  assert.equal(calls.length, 3)
  assert.deepEqual(calls[0], ['-t', SN, 'shell', 'bm', 'dump', '-n', BUNDLE])
  assert.deepEqual(calls[1], ['-t', SN, 'shell', 'bm', 'dump', '-n', BUNDLE, '-l'])
  assert.deepEqual(calls[2], [
    '-t', SN, 'shell', 'aa', 'start',
    '-b', BUNDLE, '-a', 'EntryAbility', '-m', 'entry',
  ])
})

test('launchApp returns explicit aa errors and does not throw', async () => {
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    if (args.includes('bm')) return success(dumpOutput())
    return failure('exit 1', 'permission denied')
  })
  const result = await service.launchApp({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, false)
  assert.match(result.error, /permission denied/)
})

test('launchApp rejects apps without a launchable ability before aa start', async () => {
  let aaCalls = 0
  const service = new HarmonyDeviceService({ hdcPath: HDC }, async (hdc, args) => {
    if (args.includes('aa')) aaCalls += 1
    return success(dumpOutput({ hapModuleInfos: [] }))
  })
  const result = await service.launchApp({ sn: SN, bundleName: BUNDLE })
  assert.equal(result.ok, false)
  assert.match(result.error, /没有可启动/)
  assert.equal(aaCalls, 0)
})

test('harmony_workbench auto-selects a single device and applies default/max list limits', async () => {
  const calls = []
  const fakeService = {
    async listDevices() {
      return { ok: true, hdcPath: HDC, devices: [{ sn: SN }] }
    },
    async listApps(args) {
      calls.push(args)
      return { ok: true, apps: [], total: 0 }
    },
  }
  const tool = createHarmonyWorkbenchTool(fakeService)
  assert.equal(tool.name, 'harmony_workbench')
  assert.deepEqual(tool.parameters.required, ['action'])
  assert.match(tool.description, /launch_app 会立即在所选真机上启动目标应用/)
  assert.equal((await tool.execute({ action: 'list_apps' })).ok, true)
  assert.deepEqual(calls[0], { sn: SN, query: undefined, includeSystem: false, limit: 100 })
  assert.equal(tool.parameters.properties.limit.maximum, 500)
  assert.equal((await tool.execute({ action: 'app_details' })).ok, false)
})

test('harmony_workbench requires an explicit sn when multiple devices are connected', async () => {
  const tool = createHarmonyWorkbenchTool({
    async listDevices() {
      return { ok: true, hdcPath: HDC, devices: [{ sn: 'one' }, { sn: 'two' }] }
    },
  })
  const result = await tool.execute({ action: 'list_apps' })
  assert.equal(result.ok, false)
  assert.match(result.error, /明确指定 sn/)
})

test('plugin registers RPC, icon route and tool inside ctx.effect and disposes all', () => {
  let cleanup
  const routeDisposers = []
  let toolDisposed = false
  const routes = []
  let tool
  const ctx = {
    effect(register) {
      cleanup = register()
    },
    webServer: {
      register(definition) {
        routes.push(definition)
        let disposed = false
        routeDisposers.push(() => disposed)
        return () => { disposed = true }
      },
    },
    tools: {
      register(definition) {
        tool = definition
        return () => { toolDisposed = true }
      },
    },
  }
  plugin.apply(ctx, { hdcPath: HDC })
  assert.equal(plugin.name, 'harmony-workbench')
  assert.deepEqual(plugin.inject, ['webServer', 'tools'])
  assert.deepEqual(routes.map((route) => [route.kind, route.path]), [
    ['exact', '/harmony-workbench/rpc'],
    ['exact', '/harmony-workbench/icon'],
  ])
  assert.equal(tool.name, 'harmony_workbench')
  cleanup()
  assert.deepEqual(routeDisposers.map((read) => read()), [true, true])
  assert.equal(toolDisposed, true)
})

function mockHttpRequest(body, method = 'POST', headers = {}) {
  const req = new EventEmitter()
  req.method = method
  req.headers = headers
  req.resumed = false
  req.resume = () => { req.resumed = true }
  if (body !== null) {
    process.nextTick(() => {
      req.emit('data', Buffer.from(body))
      req.emit('end')
    })
  }
  return req
}

function mockHttpResponse() {
  return {
    statusCode: 0,
    headers: {},
    body: '',
    setHeader(name, value) { this.headers[name] = value },
    end(body) { this.body = body },
  }
}

test('RPC wraps known-method business failures in the outer ok/result envelope', async () => {
  const handler = createRpcHandler({
    async handleRpc(method, args) {
      assert.equal(method, 'apps:list')
      assert.deepEqual(args, { sn: SN })
      return { ok: false, error: 'device offline' }
    },
  })
  const req = mockHttpRequest(JSON.stringify({ method: 'apps:list', args: { sn: SN } }))
  const res = mockHttpResponse()
  await handler(req, res)
  assert.equal(res.statusCode, 200)
  assert.deepEqual(JSON.parse(res.body), {
    ok: true,
    result: { ok: false, error: 'device offline' },
  })
})

test('RPC allows only POST and rejects declared or streamed bodies over 1MB', async () => {
  let serviceCalls = 0
  const handler = createRpcHandler({
    async handleRpc() {
      serviceCalls += 1
      return { ok: true }
    },
  })

  const getRes = mockHttpResponse()
  await handler(mockHttpRequest(null, 'GET'), getRes)
  assert.equal(getRes.statusCode, 405)
  assert.equal(getRes.headers.Allow, 'POST')

  const declaredReq = mockHttpRequest(null, 'POST', { 'content-length': String(1024 * 1024 + 1) })
  const declaredRes = mockHttpResponse()
  await handler(declaredReq, declaredRes)
  assert.equal(declaredReq.resumed, true)
  assert.equal(declaredRes.statusCode, 413)

  const streamedReq = mockHttpRequest(' '.repeat(1024 * 1024 + 1))
  const streamedRes = mockHttpResponse()
  await handler(streamedReq, streamedRes)
  assert.equal(streamedRes.statusCode, 413)
  assert.equal(serviceCalls, 0)
})

test('RPC routes hdc-only mirroring methods to the mirror service', async () => {
  const calls = []
  const mirror = {
    envInfo() { calls.push(['env']); return { ok: true, mode: 'hdc-polling' } },
    frame() { calls.push(['frame']); return { ok: true, base64: 'AAAA' } },
    async connect(sn) { calls.push(['connect', sn]); return { ok: true, sn } },
    disconnect(sn) { calls.push(['disconnect', sn]); return { ok: true, sn } },
    async inputCommand(sn, args) { calls.push([args.action, sn, args]); return { ok: true } },
    async capture(sn) { calls.push(['capture', sn]); return { ok: true, bytes: new Uint8Array([0xff, 0xd8, 0xff, 0xd9]) } },
  }
  const handler = createRpcHandler({
    async handleRpc() { assert.fail('device service must not see mirror methods') },
  }, mirror)
  for (const [method, args, expected] of [
    ['mirror:env', {}, { ok: true, mode: 'hdc-polling' }],
    ['frame:peek', { sn: SN }, { ok: true, base64: 'AAAA' }],
    ['device:connect', { sn: SN }, { ok: true, sn: SN }],
    ['device:disconnect', { sn: SN }, { ok: true, sn: SN }],
    ['ctl:touch', { sn: SN, x: 10, y: 20 }, { ok: true }],
    ['ctl:swipe', { sn: SN, fromX: 1, fromY: 2, toX: 3, toY: 4 }, { ok: true }],
    ['ctl:key', { sn: SN, name: 'back' }, { ok: true }],
    ['ctl:input', { sn: SN, text: 'hi' }, { ok: true }],
    ['shot:capture', { sn: SN }, { ok: true, sn: SN, mediaType: 'image/jpeg', base64: '/9j/2Q==', bytes: 4 }],
  ]) {
    const res = mockHttpResponse()
    await handler(mockHttpRequest(JSON.stringify({ method, args })), res)
    assert.equal(res.statusCode, 200)
    assert.deepEqual(JSON.parse(res.body), { ok: true, result: expected })
  }
  assert.equal(calls.length, 9)
})

test('RPC still rejects unknown methods and mirror methods fail cleanly without a service', async () => {
  const handler = createRpcHandler({ async handleRpc() { return { ok: true } } })
  const unknown = mockHttpResponse()
  await handler(mockHttpRequest(JSON.stringify({ method: 'nope:method', args: {} })), unknown)
  assert.equal(unknown.statusCode, 400)

  const mirror = mockHttpResponse()
  await handler(mockHttpRequest(JSON.stringify({ method: 'frame:peek', args: {} })), mirror)
  assert.equal(mirror.statusCode, 200)
  assert.equal(JSON.parse(mirror.body).result.ok, false)
})

test('mirror service needs no Java and resolves a usable hdc path', async () => {
  const mirror = new HarmonyMirrorService({})
  const env = await mirror.envInfo()
  assert.equal(env.ok, true)
  assert.equal(env.mode, 'hdc-polling')
  assert.ok(env.hdc.path)
  assert.equal(env.java, undefined)
})

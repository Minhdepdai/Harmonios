import {
  DEFAULT_APP_LIMIT,
  MAX_APP_LIMIT,
  HarmonyDeviceService,
} from './device-service.js'
import { HarmonyIconService, createIconHttpHandler } from './icon-service.js'
import { HarmonyMirrorService } from './mirror-service.js'

export const RPC_PATH = '/harmony-workbench/rpc'
export const ICON_PATH = '/harmony-workbench/icon'
const MAX_BODY_BYTES = 1024 * 1024
const RPC_METHODS = new Set([
  'devices:list', 'apps:list', 'apps:details', 'apps:launch',
  'mirror:env', 'mirror:devices', 'frame:peek', 'device:connect', 'device:disconnect',
  'ctl:touch', 'ctl:swipe', 'ctl:key', 'ctl:input', 'shot:capture',
])
const ACTIONS = ['list_devices', 'list_apps', 'app_details', 'launch_app']

function isObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function bounded(value, max = 2_000) {
  return String(value ?? '').trim().slice(0, max)
}

function inline(value, max = 200) {
  return bounded(value, max).replace(/\s+/g, ' ')
}

function sendJson(res, status, value) {
  const body = JSON.stringify(value)
  res.statusCode = status
  res.setHeader('Content-Type', 'application/json; charset=utf-8')
  res.setHeader('Cache-Control', 'no-store')
  res.setHeader('Content-Length', Buffer.byteLength(body))
  res.end(body)
}

class HttpError extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

function readBody(req, limit) {
  return new Promise((resolve, reject) => {
    let size = 0
    let tooLarge = false
    let settled = false
    const chunks = []

    function finish(error, value) {
      if (settled) return
      settled = true
      req.removeListener('data', onData)
      req.removeListener('end', onEnd)
      req.removeListener('aborted', onAborted)
      req.removeListener('error', onError)
      if (error) reject(error)
      else resolve(value)
    }
    function onData(chunk) {
      const buffer = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
      size += buffer.length
      if (size > limit) {
        tooLarge = true
        chunks.length = 0
      } else if (!tooLarge) {
        chunks.push(buffer)
      }
    }
    function onEnd() {
      if (tooLarge) finish(new HttpError(413, '请求体超过 1MB 限制'))
      else finish(null, Buffer.concat(chunks).toString('utf8'))
    }
    function onAborted() {
      finish(new HttpError(400, '请求体传输中断'))
    }
    function onError(error) {
      finish(new HttpError(400, `读取请求体失败: ${bounded(error?.message || error)}`))
    }

    req.on('data', onData)
    req.once('end', onEnd)
    req.once('aborted', onAborted)
    req.once('error', onError)
  })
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

async function handleMirrorMethod(mirrorService, method, args) {
  if (!mirrorService) {
    return { ok: false, error: '投屏服务未初始化；请重启 DeepSeek Harness 后重试' }
  }
  switch (method) {
    case 'mirror:env': return mirrorService.envInfo()
    case 'mirror:devices': return await mirrorService.listDevices()
    case 'frame:peek': return mirrorService.frame(args.sn)
    case 'device:connect': return await mirrorService.connect(args.sn)
    case 'device:disconnect': return mirrorService.disconnect(args.sn)
    case 'ctl:touch': return await mirrorService.inputCommand(args.sn, { action: 'touch', x: args.x, y: args.y, long: args.long === true })
    case 'ctl:swipe': return await mirrorService.inputCommand(args.sn, { action: 'swipe', fromX: args.fromX, fromY: args.fromY, toX: args.toX, toY: args.toY })
    case 'ctl:key': return await mirrorService.inputCommand(args.sn, { action: 'key', name: args.name })
    case 'ctl:input': return await mirrorService.inputCommand(args.sn, { action: 'input', text: args.text })
    case 'shot:capture': {
      const shot = await mirrorService.capture(args.sn)
      if (!shot.ok) return shot
      return { ok: true, sn: String(args.sn), mediaType: 'image/jpeg', base64: bytesToBase64(shot.bytes), bytes: shot.bytes.length }
    }
    default: return { ok: false, error: `未知投屏方法: ${method}` }
  }
}

const MIRROR_METHODS = new Set([
  'mirror:env', 'mirror:devices', 'frame:peek', 'device:connect', 'device:disconnect',
  'ctl:touch', 'ctl:swipe', 'ctl:key', 'ctl:input', 'shot:capture',
])

export function createRpcHandler(service, mirrorService) {
  return async function harmonyWorkbenchRpc(req, res) {
    if (req.method !== 'POST') {
      res.setHeader('Allow', 'POST')
      sendJson(res, 405, { ok: false, error: '仅支持 POST' })
      return
    }
    const declaredLength = Number(req.headers['content-length'])
    if (Number.isFinite(declaredLength) && declaredLength > MAX_BODY_BYTES) {
      req.resume()
      sendJson(res, 413, { ok: false, error: '请求体超过 1MB 限制' })
      return
    }

    try {
      const body = await readBody(req, MAX_BODY_BYTES)
      let payload
      try {
        payload = JSON.parse(body)
      } catch {
        throw new HttpError(400, '请求体必须是合法 JSON')
      }
      if (!isObject(payload) || typeof payload.method !== 'string') {
        throw new HttpError(400, '请求必须是包含 method 的 JSON 对象')
      }
      if (!RPC_METHODS.has(payload.method)) {
        throw new HttpError(400, `未知 RPC method: ${inline(payload.method, 100)}`)
      }
      const args = payload.args === undefined ? {} : payload.args
      if (!isObject(args)) throw new HttpError(400, 'args 必须是 JSON 对象')

      const result = MIRROR_METHODS.has(payload.method)
        ? await handleMirrorMethod(mirrorService, payload.method, args)
        : await service.handleRpc(payload.method, args)
      sendJson(res, 200, { ok: true, result })
    } catch (error) {
      const status = error instanceof HttpError ? error.status : 500
      const message = status === 500 ? 'Harmony Workbench RPC 内部错误' : error.message
      sendJson(res, status, { ok: false, error: bounded(message) || 'RPC 请求失败' })
    }
  }
}

const deviceSchema = {
  type: 'object',
  additionalProperties: false,
  properties: {
    sn: { type: 'string' },
    name: { type: 'string' },
    model: { type: 'string' },
    version: { type: 'string' },
    transport: { type: 'string' },
  },
  required: ['sn', 'name', 'model', 'version', 'transport'],
}

const appSummarySchema = {
  type: 'object',
  additionalProperties: false,
  properties: {
    bundleName: { type: 'string' },
    label: { type: 'string' },
    kind: { type: 'string', enum: ['user', 'system', 'atomic'] },
    versionName: { type: 'string' },
  },
  required: ['bundleName', 'label', 'kind'],
}

const appDetailsSchema = {
  type: 'object',
  additionalProperties: false,
  properties: {
    bundleName: { type: 'string' },
    label: { type: 'string' },
    kind: { type: 'string', enum: ['user', 'system', 'atomic'] },
    versionName: { type: 'string' },
    abilityName: { type: 'string' },
    moduleName: { type: 'string' },
    isSystemApp: { type: 'boolean' },
    removable: { type: 'boolean' },
  },
  required: [
    'bundleName', 'label', 'kind', 'versionName', 'abilityName',
    'moduleName', 'isSystemApp', 'removable',
  ],
}

function renderToolResult(args, value) {
  if (!value || value.ok !== true) {
    return [{ type: 'text', text: `鸿蒙设备操作失败：${bounded(value?.error, 2_000) || '未知错误'}` }]
  }
  if (Array.isArray(value.devices)) {
    if (value.devices.length === 0) {
      return [{ type: 'text', text: `未发现已连接的鸿蒙设备。hdc：${inline(value.hdcPath, 500)}` }]
    }
    const shown = value.devices.slice(0, 50)
    const lines = shown.map((device) => [
      `- ${inline(device.sn, 300)} | ${inline(device.name)} | ${inline(device.model)}`,
      `| ${inline(device.version, 100) || '版本未知'} | ${inline(device.transport, 30)}`,
    ].join(' '))
    if (value.devices.length > shown.length) lines.push(`…其余 ${value.devices.length - shown.length} 台设备未显示`)
    return [{ type: 'text', text: `发现 ${value.devices.length} 台鸿蒙设备：\n${lines.join('\n')}` }]
  }
  if (Array.isArray(value.apps)) {
    const lines = value.apps.map((app) => {
      const version = app.versionName ? ` | ${inline(app.versionName, 100)}` : ''
      return `- ${inline(app.bundleName, 300)} | ${inline(app.label)} | ${app.kind}${version}`
    })
    const summary = `应用 ${value.apps.length}/${value.total} 条${value.apps.length < value.total ? '（受筛选或 limit 限制）' : ''}`
    return [{ type: 'text', text: lines.length ? `${summary}：\n${lines.join('\n')}` : `${summary}。` }]
  }
  if (value.app) {
    const app = value.app
    const lines = [
      `应用：${inline(app.label)} (${inline(app.bundleName, 300)})`,
      `类型：${app.kind} | 版本：${inline(app.versionName, 100) || '未知'} | 系统应用：${app.isSystemApp ? '是' : '否'} | 可卸载：${app.removable ? '是' : '否'}`,
      `主 Ability：${inline(app.abilityName, 300) || '无'}${app.moduleName ? ` | Module：${inline(app.moduleName, 300)}` : ''}`,
    ]
    if (args?.action === 'launch_app') {
      lines.unshift('已在真机上执行应用启动。')
      if (value.output) lines.push(`输出：\n${bounded(value.output, 2_000)}`)
    }
    return [{ type: 'text', text: lines.join('\n') }]
  }
  return [{ type: 'text', text: bounded(value.output, 2_000) || '操作完成' }]
}

async function resolveToolSn(service, args) {
  if (args.sn !== undefined) {
    if (typeof args.sn !== 'string' || !args.sn.trim()) return { ok: false, error: 'sn 必须是非空字符串' }
    return { ok: true, sn: args.sn.trim() }
  }
  const listed = await service.listDevices()
  if (!listed.ok) return listed
  if (listed.devices.length === 0) return { ok: false, error: '未发现已连接的鸿蒙设备' }
  if (listed.devices.length > 1) {
    const choices = listed.devices.slice(0, 8).map((device) => device.sn).join(', ')
    return {
      ok: false,
      error: `检测到 ${listed.devices.length} 台设备，请明确指定 sn（${inline(choices, 800)}${listed.devices.length > 8 ? '…' : ''}）`,
    }
  }
  return { ok: true, sn: listed.devices[0].sn }
}

export function createHarmonyWorkbenchTool(service) {
  return {
    name: 'harmony_workbench',
    description: '查看已连接鸿蒙设备及设备上的应用，或获取应用详情、启动应用。launch_app 会立即在所选真机上启动目标应用，产生可见副作用；执行前确认设备和应用。此工具不提供投屏、点击或按键控制。',
    parameters: {
      type: 'object',
      additionalProperties: false,
      properties: {
        action: {
          type: 'string',
          enum: ACTIONS,
          description: 'list_devices：枚举设备；list_apps：列出应用；app_details：读取主 Ability 等详情；launch_app：在真机启动应用。',
        },
        sn: {
          type: 'string',
          description: '目标设备序列号。除 list_devices 外可省略：仅连接一台设备时自动选择；多台设备时必须明确指定。',
        },
        bundleName: {
          type: 'string',
          description: '应用包名；app_details 和 launch_app 必填。',
        },
        query: {
          type: 'string',
          description: '仅用于 list_apps，按包名或应用标签进行不区分大小写的包含匹配。',
        },
        includeSystem: {
          type: 'boolean',
          default: false,
          description: '仅用于 list_apps；true 时包含系统应用和原子化服务，默认仅列用户应用。',
        },
        limit: {
          type: 'integer',
          minimum: 1,
          maximum: MAX_APP_LIMIT,
          default: DEFAULT_APP_LIMIT,
          description: `仅用于 list_apps；最多返回多少条应用，默认 ${DEFAULT_APP_LIMIT}，最大 ${MAX_APP_LIMIT}。total 不受 limit 影响。`,
        },
      },
      required: ['action'],
    },
    output: {
      schema: {
        type: 'object',
        additionalProperties: false,
        properties: {
          ok: { type: 'boolean' },
          hdcPath: { type: 'string' },
          devices: { type: 'array', items: deviceSchema },
          apps: { type: 'array', items: appSummarySchema },
          total: { type: 'integer' },
          app: appDetailsSchema,
          output: { type: 'string' },
          error: { type: 'string' },
        },
        required: ['ok'],
      },
      render: renderToolResult,
    },
    timeoutMs: 180_000,
    isConcurrencySafe(args) {
      return args?.action !== 'launch_app'
    },
    async execute(args) {
      try {
        if (!isObject(args) || !ACTIONS.includes(args.action)) {
          return { ok: false, error: `action 必填，且必须是 ${ACTIONS.join(' / ')}` }
        }
        if (args.action === 'list_devices') return await service.listDevices()

        const selected = await resolveToolSn(service, args)
        if (!selected.ok) return selected
        const sn = selected.sn
        if (args.action === 'list_apps') {
          return await service.listApps({
            sn,
            query: args.query,
            includeSystem: args.includeSystem === true,
            limit: args.limit === undefined ? DEFAULT_APP_LIMIT : args.limit,
          })
        }
        if ((args.action === 'app_details' || args.action === 'launch_app')
          && (typeof args.bundleName !== 'string' || !args.bundleName.trim())) {
          return { ok: false, error: `${args.action} 必须提供 bundleName` }
        }
        if (args.action === 'app_details') {
          return await service.getAppDetails({ sn, bundleName: args.bundleName.trim() })
        }
        return await service.launchApp({ sn, bundleName: args.bundleName.trim() })
      } catch (error) {
        return { ok: false, error: bounded(error?.message || error) || '鸿蒙设备操作失败' }
      }
    },
  }
}

export default {
  name: 'harmony-workbench',
  inject: ['webServer', 'tools'],
  apply(ctx, config) {
    const service = new HarmonyDeviceService({
      hdcPath: (config || {}).hdcPath,
      pythonPath: (config || {}).pythonPath,
    })
    const iconService = new HarmonyIconService(service, { pythonPath: (config || {}).pythonPath })
    const mirrorService = new HarmonyMirrorService({
      javaPath: (config || {}).javaPath,
      hdcPath: (config || {}).hdcPath,
      wiredScale: (config || {}).wiredScale,
      wiredFps: (config || {}).wiredFps,
      wirelessScale: (config || {}).wirelessScale,
      wirelessFps: (config || {}).wirelessFps,
    })
    ctx.effect(() => {
      const unregisterRoute = ctx.webServer.register({
        kind: 'exact',
        path: RPC_PATH,
        handler: createRpcHandler(service, mirrorService),
      })
      const unregisterIconRoute = ctx.webServer.register({
        kind: 'exact',
        path: ICON_PATH,
        handler: createIconHttpHandler(iconService),
      })
      let unregisterTool
      try {
        unregisterTool = ctx.tools.register(createHarmonyWorkbenchTool(service))
      } catch (error) {
        unregisterIconRoute()
        unregisterRoute()
        throw error
      }
      return () => {
        try {
          unregisterTool()
        } finally {
          try {
            unregisterIconRoute()
          } finally {
            unregisterRoute()
          }
        }
      }
    })
  },
}

import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

export const DEFAULT_APP_LIMIT = 100
export const MAX_APP_LIMIT = 500

const DEFAULT_TIMEOUT_MS = 15_000
const DEFAULT_MAX_BUFFER = 16 * 1024 * 1024
const LABEL_CONCURRENCY = 4
const SN_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,255}$/
const BUNDLE_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._-]{0,255}$/
const ABILITY_PATTERN = /^[A-Za-z_][A-Za-z0-9_.$-]{0,255}$/
const MODULE_PATTERN = /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,255}$/

function text(value, max = 2_000) {
  return String(value ?? '').trim().slice(0, max)
}

function errorMessage(error) {
  return text(error instanceof Error ? error.message : error, 2_000) || '未知错误'
}

function isObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

export function validateSn(sn) {
  return typeof sn === 'string' && SN_PATTERN.test(sn)
}

export function validateBundleName(bundleName) {
  return typeof bundleName === 'string' && BUNDLE_PATTERN.test(bundleName)
}

function invalidSnResult() {
  return { ok: false, error: '无效的设备序列号 sn；仅允许字母、数字、点、冒号、下划线和连字符' }
}

function invalidBundleResult() {
  return { ok: false, error: '无效的 bundleName；仅允许字母、数字、点、下划线和连字符' }
}

function defaultRunner(command, args, options) {
  return new Promise((resolve) => {
    execFile(command, args, {
      encoding: 'utf8',
      timeout: options.timeout,
      maxBuffer: options.maxBuffer,
      windowsHide: true,
      shell: false,
    }, (error, stdout, stderr) => {
      resolve({
        ok: !error,
        stdout: String(stdout || ''),
        stderr: String(stderr || ''),
        error: error ? errorMessage(error) : '',
        exitCode: typeof error?.code === 'number' ? error.code : error ? -1 : 0,
      })
    })
  })
}

function sdkHdcCandidates(sdkHome) {
  if (!sdkHome) return []
  return [
    join(sdkHome, 'default', 'openharmony', 'toolchains', 'hdc'),
    join(sdkHome, 'default', 'openharmony', 'toolchains', 'hdc.exe'),
    join(sdkHome, 'openharmony', 'toolchains', 'hdc'),
    join(sdkHome, 'openharmony', 'toolchains', 'hdc.exe'),
    join(sdkHome, 'toolchains', 'hdc'),
    join(sdkHome, 'toolchains', 'hdc.exe'),
    join(sdkHome, 'hdc'),
    join(sdkHome, 'hdc.exe'),
  ]
}

export function resolveHdcPath(config = {}, env = process.env, exists = existsSync) {
  const configured = text(config.hdcPath, 4_096)
  if (configured) return configured
  const fromEnv = text(env.HDC_PATH, 4_096)
  if (fromEnv) return fromEnv

  const home = homedir()
  const candidates = [
    ...sdkHdcCandidates(text(env.DEVECO_SDK_HOME, 4_096)),
    '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc',
    '/Applications/DevEco Studio.app/Contents/sdk/default/openharmony/toolchains/hdc',
    join(home, 'Library', 'Huawei', 'Sdk', 'default', 'openharmony', 'toolchains', 'hdc'),
    join(home, 'Huawei', 'Sdk', 'default', 'openharmony', 'toolchains', 'hdc'),
    'C:\\Program Files\\Huawei\\DevEco Studio\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
    'C:\\Program Files\\Huawei\\command-line-tools\\sdk\\default\\openharmony\\toolchains\\hdc.exe',
    '/opt/DevEco Studio/sdk/default/openharmony/toolchains/hdc',
    '/opt/huawei/command-line-tools/sdk/default/openharmony/toolchains/hdc',
    '/usr/local/bin/hdc',
    '/opt/homebrew/bin/hdc',
  ]
  return candidates.find((candidate) => exists(candidate)) || 'hdc'
}

function inferTransport(sn, line = '') {
  if (/\bTCP\b/i.test(line)) return 'TCP'
  if (/\bUSB\b/i.test(line)) return 'USB'
  return sn.includes(':') ? 'TCP' : 'USB'
}

export function parseTargets(output) {
  const devices = new Map()
  for (const rawLine of String(output || '').split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line || /^\[?empty\]?$/i.test(line)) continue
    if (/^(?:list targets|connected devices)\b/i.test(line)) continue
    const sn = line.split(/\s+/, 1)[0]
    if (!validateSn(sn) || /^\[?empty\]?$/i.test(sn)) continue
    if (!devices.has(sn)) devices.set(sn, { sn, transport: inferTransport(sn, line) })
  }
  return [...devices.values()]
}

export function parseBundleList(output) {
  const names = new Set()
  for (const rawLine of String(output || '').split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line || /^\[?empty\]?$/i.test(line)) continue
    const match = /^(?:bundleName\s*:\s*)?([A-Za-z0-9][A-Za-z0-9._-]*)$/i.exec(line)
    if (match && validateBundleName(match[1])) names.add(match[1])
  }
  return [...names]
}

function hasNamespace(bundleName, namespace) {
  return bundleName === namespace || bundleName.startsWith(`${namespace}.`)
}

export function classifyBundle(bundleName) {
  if (hasNamespace(bundleName, 'com.atomicservice')) return 'atomic'
  if (['com.huawei', 'com.ohos', 'ohos'].some((prefix) => hasNamespace(bundleName, prefix))) {
    return 'system'
  }
  return 'user'
}

export function fallbackLabel(bundleName) {
  return text(String(bundleName).split('.').filter(Boolean).pop() || bundleName, 200)
}

/** Extract the first complete JSON object, ignoring bm's "bundle:" prefix and log suffixes. */
export function extractBundleJson(output) {
  const source = String(output || '')
  for (let start = source.indexOf('{'); start >= 0; start = source.indexOf('{', start + 1)) {
    let depth = 0
    let inString = false
    let escaped = false
    for (let index = start; index < source.length; index += 1) {
      const char = source[index]
      if (inString) {
        if (escaped) escaped = false
        else if (char === '\\') escaped = true
        else if (char === '"') inString = false
        continue
      }
      if (char === '"') {
        inString = true
      } else if (char === '{') {
        depth += 1
      } else if (char === '}') {
        depth -= 1
        if (depth === 0) {
          try {
            const parsed = JSON.parse(source.slice(start, index + 1))
            if (isObject(parsed)) return parsed
          } catch {
            // A log line may contain braces; continue looking for the real object.
          }
          break
        }
      }
    }
  }
  return null
}

function bundleInfo(root) {
  if (isObject(root?.bundleInfo)) return root.bundleInfo
  if (isObject(root?.bundle)) return root.bundle
  return isObject(root) ? root : {}
}

function cleanLabel(value) {
  if (typeof value !== 'string' && typeof value !== 'number') return ''
  const label = text(value, 200).replace(/^(["'])(.*)\1$/, '$2').trim()
  if (!label || /^\$(?:string|media):/i.test(label)) return ''
  return label
}

function versionFromInfo(info) {
  return text(info?.versionName ?? info?.applicationInfo?.versionName, 100)
}

export function parseLabelDump(output, bundleName, useFallback = true) {
  const source = String(output || '').trim()
  const root = extractBundleJson(source)
  const info = bundleInfo(root)
  let label = cleanLabel(info?.applicationInfo?.label) || cleanLabel(info?.label) || cleanLabel(root?.label)

  if (!label && source) {
    const match = /^\s*(?:app(?:lication)?[ _-]?)?label\s*[:=]\s*(.+?)\s*$/im.exec(source)
    if (match) label = cleanLabel(match[1])
  }
  if (!label && source && !source.includes('\n') && !source.startsWith('{') && !/^bundle\s*:/i.test(source)) {
    try {
      const parsed = JSON.parse(source)
      label = typeof parsed === 'string' ? cleanLabel(parsed) : cleanLabel(source)
    } catch {
      label = cleanLabel(source)
    }
  }
  const versionName = versionFromInfo(info)
  return {
    label: label || (useFallback ? fallbackLabel(bundleName) : ''),
    ...(versionName ? { versionName } : {}),
  }
}

function asArray(value) {
  if (Array.isArray(value)) return value
  return value === undefined || value === null ? [] : [value]
}

function skillMatchesHome(skill) {
  const actions = asArray(skill?.actions ?? skill?.action)
  const entities = asArray(skill?.entities ?? skill?.entity)
  return actions.includes('action.system.home') || entities.includes('entity.system.home')
}

/** Choose a launchable entry ability in home-skill, declared-main, entry-module, first-visible order. */
export function selectMainAbility(root) {
  const info = bundleInfo(root)
  const applicationInfo = isObject(info.applicationInfo) ? info.applicationInfo : {}
  const globalMainNames = [
    info.mainElementName,
    info.mainAbility,
    applicationInfo.mainElementName,
    applicationInfo.mainAbility,
  ].filter((name) => typeof name === 'string' && name)
  const candidates = []

  for (const moduleInfo of asArray(info.hapModuleInfos)) {
    if (!isObject(moduleInfo) || moduleInfo.enabled === false || moduleInfo.visible === false) continue
    const moduleName = text(moduleInfo.name ?? moduleInfo.moduleName, 256)
    const moduleMainNames = [moduleInfo.mainElementName, moduleInfo.mainAbility]
      .filter((name) => typeof name === 'string' && name)
    const abilities = asArray(moduleInfo.abilityInfos ?? moduleInfo.abilities)
    for (const ability of abilities) {
      if (!isObject(ability) || ability.enabled === false || ability.visible === false) continue
      const abilityName = text(ability.name ?? ability.abilityName ?? ability.elementName, 256)
      if (!abilityName) continue
      const skills = asArray(ability.skills)
      candidates.push({
        abilityName,
        moduleName: text(ability.moduleName, 256) || moduleName,
        home: skills.some(skillMatchesHome),
        main: [...globalMainNames, ...moduleMainNames].includes(abilityName),
        entry: moduleInfo.isEntry === true || moduleInfo.moduleType === 'entry' || moduleInfo.type === 'entry',
      })
    }
  }

  const selected = candidates.find((candidate) => candidate.home)
    || candidates.find((candidate) => candidate.main)
    || candidates.find((candidate) => candidate.entry)
    || candidates[0]
  return selected ? { abilityName: selected.abilityName, moduleName: selected.moduleName } : null
}

function normalizeLimit(limit) {
  if (limit === undefined || limit === null) return { value: undefined }
  if (!Number.isInteger(limit) || limit < 1 || limit > MAX_APP_LIMIT) {
    return { error: `limit 必须是 1-${MAX_APP_LIMIT} 之间的整数` }
  }
  return { value: limit }
}

function commandFailure(prefix, result) {
  const detail = text(result?.stderr || result?.error || result?.stdout, 2_000)
  return { ok: false, error: detail ? `${prefix}: ${detail}` : prefix }
}

async function mapWithConcurrency(items, concurrency, mapper) {
  const results = []
  for (let offset = 0; offset < items.length; offset += concurrency) {
    const batch = items.slice(offset, offset + concurrency)
    results.push(...await Promise.all(batch.map(mapper)))
  }
  return results
}

export class HarmonyDeviceService {
  constructor(config = {}, options = {}) {
    if (typeof options === 'function') options = { runner: options }
    this.config = config || {}
    this.env = options.env || process.env
    this.runner = options.runner || defaultRunner
    this.exists = options.exists || existsSync
    this.timeout = options.timeout || DEFAULT_TIMEOUT_MS
    this.maxBuffer = options.maxBuffer || DEFAULT_MAX_BUFFER
    this.labelConcurrency = Math.max(1, Math.min(8, options.labelConcurrency || LABEL_CONCURRENCY))
    this.hdcPath = resolveHdcPath(this.config, this.env, this.exists)
  }

  async _run(args, overrides = {}) {
    try {
      const result = await this.runner(this.hdcPath, args, {
        timeout: overrides.timeout || this.timeout,
        maxBuffer: overrides.maxBuffer || this.maxBuffer,
      })
      return {
        ok: result?.ok === true,
        stdout: String(result?.stdout || ''),
        stderr: String(result?.stderr || ''),
        error: text(result?.error, 2_000),
        exitCode: result?.exitCode,
      }
    } catch (error) {
      return { ok: false, stdout: '', stderr: '', error: errorMessage(error), exitCode: -1 }
    }
  }

  async _param(sn, key) {
    const result = await this._run(['-t', sn, 'shell', 'param', 'get', key], { maxBuffer: 1024 * 1024 })
    return result.ok ? text(result.stdout, 500) : ''
  }

  async listDevices() {
    let listing = await this._run(['list', 'targets', '-v'], { maxBuffer: 2 * 1024 * 1024 })
    if (!listing.ok) {
      const fallback = await this._run(['list', 'targets'], { maxBuffer: 2 * 1024 * 1024 })
      if (!fallback.ok) return commandFailure('无法枚举鸿蒙设备（hdc list targets）', fallback)
      listing = fallback
    }
    const targets = parseTargets(listing.stdout)
    const devices = await mapWithConcurrency(targets, 4, async ({ sn, transport }) => {
      const [productName, productModel, softwareVersion] = await Promise.all([
        this._param(sn, 'const.product.name'),
        this._param(sn, 'const.product.model'),
        this._param(sn, 'const.product.software.version'),
      ])
      return {
        sn,
        name: productName || productModel || sn,
        model: productModel || productName || sn,
        version: softwareVersion || '',
        transport,
      }
    })
    return { ok: true, hdcPath: this.hdcPath, devices }
  }

  async listApps(args = {}) {
    const sn = args?.sn
    if (!validateSn(sn)) return invalidSnResult()
    if (args.query !== undefined && typeof args.query !== 'string') {
      return { ok: false, error: 'query 必须是字符串' }
    }
    const normalizedLimit = normalizeLimit(args.limit)
    if (normalizedLimit.error) return { ok: false, error: normalizedLimit.error }

    const listing = await this._run(['-t', sn, 'shell', 'bm', 'dump', '-a'])
    if (!listing.ok) return commandFailure(`无法读取设备 ${sn} 的应用列表`, listing)
    const includeSystem = args.includeSystem === true
    const names = parseBundleList(listing.stdout).filter((bundleName) => {
      const kind = classifyBundle(bundleName)
      return includeSystem || kind === 'user'
    })

    const withLabels = await mapWithConcurrency(names, this.labelConcurrency, async (bundleName) => {
      const kind = classifyBundle(bundleName)
      if (kind !== 'user') return { bundleName, kind, label: fallbackLabel(bundleName) }
      try {
        const labelResult = await this._run(['-t', sn, 'shell', 'bm', 'dump', '-n', bundleName, '-l'])
        if (!labelResult.ok) return { bundleName, kind, label: fallbackLabel(bundleName) }
        return { bundleName, kind, ...parseLabelDump(labelResult.stdout, bundleName) }
      } catch {
        return { bundleName, kind, label: fallbackLabel(bundleName) }
      }
    })

    const query = (args.query || '').trim().toLocaleLowerCase()
    const filtered = query
      ? withLabels.filter((app) => app.bundleName.toLocaleLowerCase().includes(query)
        || app.label.toLocaleLowerCase().includes(query))
      : withLabels
    const apps = normalizedLimit.value === undefined ? filtered : filtered.slice(0, normalizedLimit.value)
    return { ok: true, apps, total: filtered.length }
  }

  async getAppDetails(args = {}) {
    const { sn, bundleName } = args
    if (!validateSn(sn)) return invalidSnResult()
    if (!validateBundleName(bundleName)) return invalidBundleResult()
    const dumped = await this._run(['-t', sn, 'shell', 'bm', 'dump', '-n', bundleName])
    if (!dumped.ok) return commandFailure(`无法读取应用 ${bundleName} 的详情`, dumped)
    const root = extractBundleJson(dumped.stdout)
    if (!root) return { ok: false, error: `无法解析应用 ${bundleName} 的 bm dump JSON` }
    const info = bundleInfo(root)
    const applicationInfo = isObject(info.applicationInfo) ? info.applicationInfo : {}
    const kind = classifyBundle(bundleName)
    const isSystemApp = applicationInfo.isSystemApp === true || info.isSystemApp === true || kind === 'system'
    const removableValue = applicationInfo.removable ?? info.removable
    const main = selectMainAbility(root)
    const labelDump = await this._run(['-t', sn, 'shell', 'bm', 'dump', '-n', bundleName, '-l'])
    const labelInfo = labelDump.ok ? parseLabelDump(labelDump.stdout, bundleName, false) : {}
    const app = {
      bundleName,
      label: labelInfo.label || cleanLabel(applicationInfo.label) || cleanLabel(info.label) || fallbackLabel(bundleName),
      kind,
      versionName: labelInfo.versionName || versionFromInfo(info),
      abilityName: main?.abilityName || '',
      moduleName: main?.moduleName || '',
      isSystemApp,
      removable: typeof removableValue === 'boolean' ? removableValue : !isSystemApp,
    }
    return { ok: true, app }
  }

  async launchApp(args = {}) {
    const { sn, bundleName } = args
    if (!validateSn(sn)) return invalidSnResult()
    if (!validateBundleName(bundleName)) return invalidBundleResult()
    const details = await this.getAppDetails({ sn, bundleName })
    if (!details.ok) return details
    const { app } = details
    if (!app.abilityName) {
      return { ok: false, error: `应用 ${bundleName} 没有可启动的 enabled 且 visible 主 Ability` }
    }
    if (!ABILITY_PATTERN.test(app.abilityName) || (app.moduleName && !MODULE_PATTERN.test(app.moduleName))) {
      return { ok: false, error: `应用 ${bundleName} 的主 Ability 或 module 名称无效，已拒绝启动` }
    }
    const launchArgs = ['-t', sn, 'shell', 'aa', 'start', '-b', bundleName, '-a', app.abilityName]
    if (app.moduleName) launchArgs.push('-m', app.moduleName)
    const launched = await this._run(launchArgs, { maxBuffer: 2 * 1024 * 1024 })
    const output = text([launched.stdout, launched.stderr].filter(Boolean).join('\n'), 8_000)
    if (!launched.ok) {
      const detail = output || text(launched.error, 2_000)
      return { ok: false, error: `启动应用 ${bundleName} / ${app.abilityName} 失败${detail ? `: ${detail}` : ''}` }
    }
    return { ok: true, app, output }
  }

  async handleRpc(method, args = {}) {
    if (!isObject(args)) return { ok: false, error: 'args 必须是 JSON 对象' }
    switch (method) {
      case 'devices:list':
        return this.listDevices()
      case 'apps:list':
        return this.listApps(args)
      case 'apps:details':
        return this.getAppDetails(args)
      case 'apps:launch':
        return this.launchApp(args)
      default:
        return { ok: false, error: `未知 RPC method: ${text(method, 100) || '(empty)'}` }
    }
  }
}

export default HarmonyDeviceService

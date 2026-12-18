<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'

interface ReleaseAsset {
  name: string
  browser_download_url: string
  size: number
  download_count: number
}

interface GitHubRelease {
  id: number
  tag_name: string
  name: string | null
  html_url: string
  published_at: string
  prerelease: boolean
  draft: boolean
  body: string | null
  assets: ReleaseAsset[]
}

const props = withDefaults(defineProps<{ lang?: 'zh' | 'en' }>(), {
  lang: 'zh'
})

const REPO = 'oboard/Harmonios'
const RELEASES_PAGE = `https://github.com/${REPO}/releases`
const ACTIONS_PAGE = `https://github.com/${REPO}/actions/workflows/installer-release.yml`
const API_URL = `https://api.github.com/repos/${REPO}/releases?per_page=10`

const mirrors = [
  { id: 'direct', labelZh: 'GitHub 官方直连', labelEn: 'GitHub Direct', prefix: '' },
  { id: 'ghfast', labelZh: 'ghfast.top（国内推荐）', labelEn: 'ghfast.top (China Mirror)', prefix: 'https://ghfast.top/' },
  { id: 'ghproxy-com', labelZh: 'gh-proxy.com（加速节点）', labelEn: 'gh-proxy.com (Mirror)', prefix: 'https://gh-proxy.com/' },
  { id: 'mirror-ghproxy', labelZh: 'mirror.ghproxy.com', labelEn: 'mirror.ghproxy.com', prefix: 'https://mirror.ghproxy.com/' },
  { id: 'ghproxy-net', labelZh: 'ghproxy.net', labelEn: 'ghproxy.net', prefix: 'https://ghproxy.net/' }
]

const selectedMirrorId = ref<string>(props.lang === 'zh' ? 'ghfast' : 'direct')
const customPrefix = ref<string>('')
const loading = ref<boolean>(true)
const errorMsg = ref<string>('')
const releases = ref<GitHubRelease[]>([])
const copiedKey = ref<string>('')

const isZh = computed(() => props.lang === 'zh')

const activePrefix = computed(() => {
  if (selectedMirrorId.value === 'custom') {
    const trimmed = customPrefix.value.trim()
    if (!trimmed) return ''
    return trimmed.endsWith('/') ? trimmed : `${trimmed}/`
  }
  return mirrors.find(m => m.id === selectedMirrorId.value)?.prefix ?? ''
})

const latestRelease = computed<GitHubRelease | null>(() => {
  const valid = releases.value.filter(r => !r.draft)
  const installerWithHap = valid.find(
    r => r.tag_name.startsWith('installer-v') && r.assets.some(a => a.name.endsWith('.hap'))
  )
  if (installerWithHap) return installerWithHap
  const anyWithHap = valid.find(r => r.assets.some(a => a.name.endsWith('.hap')))
  return anyWithHap ?? valid[0] ?? null
})

const previousReleases = computed<GitHubRelease[]>(() => {
  if (!latestRelease.value) return []
  return releases.value
    .filter(r => !r.draft && r.id !== latestRelease.value?.id)
    .slice(0, 5)
})

const primaryHapAsset = computed<ReleaseAsset | null>(() => {
  if (!latestRelease.value) return null
  return latestRelease.value.assets.find(a => a.name.endsWith('.hap')) ?? null
})

function wrapUrl(rawUrl: string): string {
  const prefix = activePrefix.value
  if (!prefix) return rawUrl
  return `${prefix}${rawUrl}`
}

function formatSize(bytes: number): string {
  if (!bytes || bytes <= 0) return '-'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
}

function formatDate(iso: string): string {
  if (!iso) return '-'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return d.toISOString().slice(0, 10)
}

async function copyText(text: string, key: string) {
  try {
    await navigator.clipboard.writeText(text)
    copiedKey.value = key
    window.setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = ''
    }, 1800)
  } catch {
    // ignore clipboard failures in restricted contexts
  }
}

async function fetchReleases() {
  loading.value = true
  errorMsg.value = ''
  try {
    const res = await fetch(API_URL, {
      headers: { Accept: 'application/vnd.github+json' }
    })
    if (!res.ok) {
      if (res.status === 403 || res.status === 429) {
        throw new Error(
          isZh.value
            ? 'GitHub API 当前触发了请求频率限制，请直接前往 Releases 页面或使用下方镜像节点手动下载。'
            : 'GitHub API rate limit reached. Please open the Releases page directly or use a mirror prefix below.'
        )
      }
      throw new Error(`HTTP ${res.status}`)
    }
    const data = (await res.json()) as GitHubRelease[]
    releases.value = Array.isArray(data) ? data : []
  } catch (err) {
    errorMsg.value =
      err instanceof Error && err.message
        ? err.message
        : isZh.value
          ? '暂时无法同步最新 Release 数据，请检查网络或直接访问 GitHub Releases。'
          : 'Unable to sync latest Release metadata right now. Please visit GitHub Releases directly.'
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  fetchReleases()
})
</script>

<template>
  <div class="hm-dl">
    <!-- Mirror selector card (EasyTier style) -->
    <section class="hm-dl-card hm-dl-mirrors">
      <div class="hm-dl-mirrors__head">
        <div>
          <span class="hm-dl-badge">{{ isZh ? '下载通道' : 'Download Channel' }}</span>
          <h3 class="hm-dl-title">
            {{ isZh ? '选择 GitHub 下载源 / 国内镜像加速' : 'Choose GitHub Source or Mirror Accelerator' }}
          </h3>
        </div>
        <button class="hm-dl-refresh" type="button" :disabled="loading" @click="fetchReleases">
          {{ loading ? (isZh ? '同步中…' : 'Syncing…') : (isZh ? '↻ 刷新版本' : '↻ Refresh') }}
        </button>
      </div>

      <p class="hm-dl-desc">
        {{
          isZh
            ? '切换后下方所有 HAP 下载链接与终端命令会自动替换为对应加速地址。中国大陆网络推荐默认使用 ghfast.top 或 gh-proxy.com。'
            : 'All HAP download links and curl commands below update automatically when you switch channels.'
        }}
      </p>

      <div class="hm-dl-chip-row">
        <button
          v-for="m in mirrors"
          :key="m.id"
          type="button"
          class="hm-dl-chip"
          :class="{ 'is-active': selectedMirrorId === m.id }"
          @click="selectedMirrorId = m.id"
        >
          {{ isZh ? m.labelZh : m.labelEn }}
        </button>
        <button
          type="button"
          class="hm-dl-chip"
          :class="{ 'is-active': selectedMirrorId === 'custom' }"
          @click="selectedMirrorId = 'custom'"
        >
          {{ isZh ? '自定义前缀' : 'Custom Prefix' }}
        </button>
      </div>

      <div v-if="selectedMirrorId === 'custom'" class="hm-dl-custom">
        <input
          v-model="customPrefix"
          type="url"
          :placeholder="isZh ? '例如：https://ghfast.top/' : 'e.g. https://ghfast.top/'"
        />
      </div>
    </section>

    <!-- Latest release panel -->
    <section class="hm-dl-card hm-dl-latest">
      <div v-if="loading" class="hm-dl-state">
        {{ isZh ? '正在从 GitHub Releases 同步最新构建版本号…' : 'Syncing latest build version from GitHub Releases…' }}
      </div>

      <div v-else-if="errorMsg" class="hm-dl-state hm-dl-state--warn">
        <p>{{ errorMsg }}</p>
        <div class="hm-dl-actions">
          <a class="hm-dl-btn hm-dl-btn--primary" :href="RELEASES_PAGE" target="_blank" rel="noreferrer">
            {{ isZh ? '前往 GitHub Releases 下载' : 'Open GitHub Releases' }}
          </a>
          <a class="hm-dl-btn" :href="ACTIONS_PAGE" target="_blank" rel="noreferrer">
            {{ isZh ? '查看 GitHub Actions 构建' : 'View GitHub Actions Builds' }}
          </a>
        </div>
      </div>

      <div v-else-if="!latestRelease" class="hm-dl-state">
        <p>
          {{
            isZh
              ? '暂未检测到已发布的 installer-v* Release，你可以先前往 GitHub Actions 下载最新构建产物（Artifact）。'
              : 'No published installer-v* Release found yet. You can download the latest build artifact from GitHub Actions.'
          }}
        </p>
        <div class="hm-dl-actions">
          <a class="hm-dl-btn hm-dl-btn--primary" :href="ACTIONS_PAGE" target="_blank" rel="noreferrer">
            {{ isZh ? '打开 GitHub Actions' : 'Open GitHub Actions' }}
          </a>
          <a class="hm-dl-btn" :href="RELEASES_PAGE" target="_blank" rel="noreferrer">
            {{ isZh ? '打开 GitHub Releases' : 'Open GitHub Releases' }}
          </a>
        </div>
      </div>

      <div v-else>
        <div class="hm-dl-latest__head">
          <div>
            <div class="hm-dl-version-row">
              <span class="hm-dl-badge hm-dl-badge--mint">{{ isZh ? '最新版本' : 'Latest Release' }}</span>
              <span v-if="latestRelease.prerelease" class="hm-dl-badge hm-dl-badge--amber">Pre-release</span>
              <code class="hm-dl-version">{{ latestRelease.tag_name }}</code>
            </div>
            <h3 class="hm-dl-title">
              {{ latestRelease.name || latestRelease.tag_name }}
            </h3>
            <p class="hm-dl-meta">
              {{ isZh ? '发布日期' : 'Published' }}: <strong>{{ formatDate(latestRelease.published_at) }}</strong>
              <span class="hm-dl-dot">·</span>
              <a :href="latestRelease.html_url" target="_blank" rel="noreferrer">
                {{ isZh ? '查看 Release 详情 ↗' : 'View Release Notes ↗' }}
              </a>
            </p>
          </div>

          <a
            v-if="primaryHapAsset"
            class="hm-dl-btn hm-dl-btn--primary hm-dl-btn--lg"
            :href="wrapUrl(primaryHapAsset.browser_download_url)"
            target="_blank"
            rel="noreferrer"
          >
            {{ isZh ? `下载 ${primaryHapAsset.name}` : `Download ${primaryHapAsset.name}` }}
            <small>{{ formatSize(primaryHapAsset.size) }}</small>
          </a>
        </div>

        <div v-if="latestRelease.assets.length > 0" class="hm-dl-assets">
          <div v-for="asset in latestRelease.assets" :key="asset.name" class="hm-dl-asset">
            <div class="hm-dl-asset__info">
              <code class="hm-dl-asset__name">{{ asset.name }}</code>
              <span class="hm-dl-asset__meta">
                {{ formatSize(asset.size) }}
                <template v-if="asset.download_count > 0">
                  · {{ asset.download_count }} {{ isZh ? '次下载' : 'downloads' }}
                </template>
              </span>
            </div>
            <div class="hm-dl-asset__btns">
              <button
                type="button"
                class="hm-dl-btn hm-dl-btn--sm"
                @click="copyText(`curl -LO &quot;${wrapUrl(asset.browser_download_url)}&quot;`, `curl-${asset.name}`)"
              >
                {{ copiedKey === `curl-${asset.name}` ? (isZh ? '已复制' : 'Copied') : 'curl' }}
              </button>
              <button
                type="button"
                class="hm-dl-btn hm-dl-btn--sm"
                @click="copyText(wrapUrl(asset.browser_download_url), `url-${asset.name}`)"
              >
                {{ copiedKey === `url-${asset.name}` ? (isZh ? '已复制' : 'Copied') : (isZh ? '复制链接' : 'Copy URL') }}
              </button>
              <a
                class="hm-dl-btn hm-dl-btn--sm hm-dl-btn--primary"
                :href="wrapUrl(asset.browser_download_url)"
                target="_blank"
                rel="noreferrer"
              >
                {{ isZh ? '下载' : 'Download' }}
              </a>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- Previous releases -->
    <section v-if="previousReleases.length > 0" class="hm-dl-card hm-dl-history">
      <h3 class="hm-dl-title">{{ isZh ? '历史版本' : 'Previous Releases' }}</h3>
      <div class="hm-dl-history__list">
        <a
          v-for="rel in previousReleases"
          :key="rel.id"
          class="hm-dl-history__item"
          :href="rel.html_url"
          target="_blank"
          rel="noreferrer"
        >
          <code>{{ rel.tag_name }}</code>
          <span class="hm-dl-history__date">{{ formatDate(rel.published_at) }}</span>
          <span class="hm-dl-history__arrow">↗</span>
        </a>
      </div>
    </section>

    <!-- Quick mirror table -->
    <section class="hm-dl-card hm-dl-notes">
      <h3 class="hm-dl-title">{{ isZh ? '常用 GitHub 加速前缀与说明' : 'Mirror Prefix Reference' }}</h3>
      <ul>
        <li v-if="isZh">
          手动加速方式：将官方 GitHub Release 下载地址前直接拼接任意镜像前缀，例如
          <code>https://ghfast.top/https://github.com/oboard/Harmonios/releases/download/...</code>
        </li>
        <li v-else>
          Manual mirror usage: prepend a mirror prefix directly before any GitHub Release URL, e.g.
          <code>https://ghfast.top/https://github.com/oboard/Harmonios/releases/download/...</code>
        </li>
        <li v-if="isZh">
          GitHub Actions 自动构建产物为<strong>未签名 HAP</strong>（<code>Installer-*-unsigned.hap</code>），下载后需使用个人华为签名安装到手机，详细步骤见 <a href="/quick-start">快速上手</a>。
        </li>
        <li v-else>
          GitHub Actions produces an <strong>unsigned HAP</strong> (<code>Installer-*-unsigned.hap</code>). Sign it with your Huawei developer profile before installing — see <a href="/en/quick-start">Getting Started</a>.
        </li>
        <li v-if="isZh">
          更多构建记录请访问 <a :href="ACTIONS_PAGE" target="_blank" rel="noreferrer">GitHub Actions (installer-release.yml)</a>。
        </li>
        <li v-else>
          For CI build logs and artifacts, check <a :href="ACTIONS_PAGE" target="_blank" rel="noreferrer">GitHub Actions (installer-release.yml)</a>.
        </li>
      </ul>
    </section>
  </div>
</template>

<style scoped>
.hm-dl {
  display: flex;
  flex-direction: column;
  gap: 18px;
  margin-top: 20px;
}

.hm-dl-card {
  border: 1px solid var(--vp-c-divider);
  border-radius: 16px;
  padding: 20px 22px;
  background: color-mix(in srgb, var(--vp-c-bg-soft) 82%, transparent);
}

.hm-dl-mirrors__head,
.hm-dl-latest__head {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
}

.hm-dl-version-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 6px;
}

.hm-dl-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 9px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 600;
  color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
}

.hm-dl-badge--mint {
  color: #16a374;
  background: rgba(34, 202, 165, 0.14);
}

.dark .hm-dl-badge--mint {
  color: #55e1c3;
}

.hm-dl-badge--amber {
  color: #d97706;
  background: rgba(245, 158, 11, 0.14);
}

.hm-dl-version {
  font-size: 13px;
  font-weight: 600;
}

.hm-dl-title {
  margin: 6px 0 0 !important;
  border: none !important;
  padding: 0 !important;
  font-size: 18px !important;
  font-weight: 650;
}

.hm-dl-desc,
.hm-dl-meta {
  margin: 8px 0 0 !important;
  color: var(--vp-c-text-2);
  font-size: 14px;
  line-height: 1.65;
}

.hm-dl-dot {
  margin: 0 6px;
}

.hm-dl-refresh {
  padding: 6px 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  color: var(--vp-c-text-2);
  background: var(--vp-c-bg);
  font-size: 13px;
  cursor: pointer;
  transition: border-color 160ms ease, color 160ms ease;
}

.hm-dl-refresh:hover:not(:disabled) {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.hm-dl-refresh:disabled {
  opacity: 0.6;
  cursor: default;
}

.hm-dl-chip-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 14px;
}

.hm-dl-chip {
  padding: 7px 13px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  color: var(--vp-c-text-2);
  background: var(--vp-c-bg);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  transition: all 160ms ease;
}

.hm-dl-chip:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.hm-dl-chip.is-active {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
}

.hm-dl-custom {
  margin-top: 12px;
}

.hm-dl-custom input {
  width: 100%;
  max-width: 440px;
  padding: 8px 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  color: var(--vp-c-text-1);
  background: var(--vp-c-bg);
  font-size: 13px;
}

.hm-dl-assets {
  display: flex;
  flex-direction: column;
  gap: 10px;
  margin-top: 18px;
  padding-top: 16px;
  border-top: 1px solid var(--vp-c-divider);
}

.hm-dl-asset {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg);
}

.hm-dl-asset__info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.hm-dl-asset__name {
  font-size: 13px;
  word-break: break-all;
}

.hm-dl-asset__meta {
  color: var(--vp-c-text-3);
  font-size: 12px;
}

.hm-dl-asset__btns,
.hm-dl-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.hm-dl-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 7px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  color: var(--vp-c-text-1) !important;
  background: var(--vp-c-bg);
  font-size: 13px;
  font-weight: 600;
  text-decoration: none !important;
  cursor: pointer;
  transition: transform 150ms ease, border-color 150ms ease, opacity 150ms ease;
}

.hm-dl-btn:hover {
  border-color: var(--vp-c-brand-1);
  transform: translateY(-1px);
}

.hm-dl-btn--primary {
  border-color: transparent;
  color: #041c22 !important;
  background: linear-gradient(115deg, #54cdd9, #52dfb1);
}

.hm-dl-btn--sm {
  padding: 5px 10px;
  font-size: 12px;
}

.hm-dl-btn--lg {
  flex-direction: column;
  gap: 1px;
  padding: 10px 18px;
}

.hm-dl-btn--lg small {
  font-size: 11px;
  font-weight: 500;
  opacity: 0.78;
}

.hm-dl-state {
  color: var(--vp-c-text-2);
  font-size: 14px;
  line-height: 1.7;
}

.hm-dl-state--warn {
  color: var(--vp-c-text-1);
}

.hm-dl-history__list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 12px;
}

.hm-dl-history__item {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg);
  text-decoration: none !important;
  color: var(--vp-c-text-1) !important;
}

.hm-dl-history__item:hover {
  border-color: var(--vp-c-brand-1);
}

.hm-dl-history__date {
  margin-left: auto;
  color: var(--vp-c-text-3);
  font-size: 12px;
}

.hm-dl-history__arrow {
  color: var(--vp-c-text-3);
  font-size: 13px;
}

.hm-dl-notes ul {
  margin: 10px 0 0;
  padding-left: 20px;
  color: var(--vp-c-text-2);
  font-size: 14px;
  line-height: 1.75;
}
</style>

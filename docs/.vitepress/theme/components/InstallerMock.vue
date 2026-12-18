<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'

type StepNum = 1 | 2 | 3 | 4

const props = withDefaults(
  defineProps<{
    lang?: 'zh' | 'en'
    step?: StepNum
    mode?: 'interactive' | 'single'
  }>(),
  {
    lang: 'zh',
    step: 1,
    mode: 'interactive'
  }
)

const isZh = computed(() => props.lang === 'zh')
const isSingle = computed(() => props.mode === 'single')
const activeStep = ref<StepNum>(props.step)
const busy = ref(false)
const busyProgress = ref(0)
const statusToast = ref('')
const wallpaperOn = ref(false)
const widgetsOn = ref(false)
const addr = ref('127.0.0.1:37269')

let timer: number | undefined

watch(
  () => props.step,
  v => {
    if (isSingle.value) activeStep.value = v
  }
)

onBeforeUnmount(() => {
  if (timer !== undefined) window.clearInterval(timer)
})

const stepsMeta = computed(() =>
  isZh.value
    ? [
        {
          id: 1 as StepNum,
          pill: '1 连接',
          title: '连接无线调试',
          where: '设置 → 系统 → 开发者选项 → 无线调试',
          hint: '填入手机上显示的调试端口（本机 IP 会自动映射为 127.0.0.1），点击「连接无线调试」，首次弹窗请选择「始终信任」。'
        },
        {
          id: 2 as StepNum,
          pill: '2 签名',
          title: '登录华为账号自动签名',
          where: 'ohos-installer → 第 2 步：签名',
          hint: '点击「登录华为账号」，安装器会在本机自动生成调试证书与 Profile，统一签名运行环境与后续安装的 iOS 应用。'
        },
        {
          id: 3 as StepNum,
          pill: '3 环境',
          title: '安装完整运行环境',
          where: 'ohos-installer → 第 3 步：环境',
          hint: '选择你自己合法获取的 iOS 27 固件（.ipsw），安装器会一次性部署共享缓存、模拟器与全部系统应用。'
        },
        {
          id: 4 as StepNum,
          pill: '4 完成',
          title: '打开果易通 & 安装 IPA',
          where: 'ohos-installer → 主界面',
          hint: '大功告成！点「打开果易通」直接进入 iOS 桌面，或点「+ 安装应用」选择 .ipa / .tipa / .deb 一键安装。'
        }
      ]
    : [
        {
          id: 1 as StepNum,
          pill: '1 Connect',
          title: 'Connect Wireless Debugging',
          where: 'Settings → System → Developer options → Wireless debugging',
          hint: 'Enter the port shown on your phone (local IP auto-maps to 127.0.0.1), tap "Connect Wireless Debugging", and choose "Always trust" on the prompt.'
        },
        {
          id: 2 as StepNum,
          pill: '2 Sign',
          title: 'Sign In & Auto-Sign',
          where: 'ohos-installer → Step 2: Sign',
          hint: 'Tap "Sign In with Huawei Account". The installer generates a local debug certificate and profile to sign the runtime and iOS apps consistently.'
        },
        {
          id: 3 as StepNum,
          pill: '3 Setup',
          title: 'Install Runtime Environment',
          where: 'ohos-installer → Step 3: Setup',
          hint: 'Select your legally obtained iOS 27 firmware (.ipsw). The installer deploys the shared cache, simulator, and system apps in one step.'
        },
        {
          id: 4 as StepNum,
          pill: '4 Ready',
          title: 'Open Harmonios & Install IPAs',
          where: 'ohos-installer → Home',
          hint: 'All set! Tap "Open Harmonios" to enter the iOS desktop, or tap "+ Install App" to install .ipa / .tipa / .deb packages.'
        }
      ]
)

const currentMeta = computed(
  () => stepsMeta.value.find(s => s.id === activeStep.value) ?? stepsMeta.value[0]
)

function showToast(msg: string) {
  statusToast.value = msg
  window.setTimeout(() => {
    if (statusToast.value === msg) statusToast.value = ''
  }, 2200)
}

function goStep(n: StepNum) {
  if (timer !== undefined) {
    window.clearInterval(timer)
    timer = undefined
  }
  busy.value = false
  busyProgress.value = 0
  statusToast.value = ''
  activeStep.value = n
}

function handleAction(step: StepNum) {
  if (busy.value) return
  if (isSingle.value) {
    if (step === 1) showToast(isZh.value ? '示意：已连接 127.0.0.1:37269' : 'Demo: Connected to 127.0.0.1:37269')
    if (step === 2) showToast(isZh.value ? '示意：本地签名证书已就绪' : 'Demo: Signing certificate ready')
    if (step === 3) showToast(isZh.value ? '示意：正在导入 iOS 固件并部署' : 'Demo: Deploying iOS firmware')
    if (step === 4) showToast(isZh.value ? '示意：正在启动果易通桌面…' : 'Demo: Launching Harmonios…')
    return
  }

  if (step === 1) {
    busy.value = true
    window.setTimeout(() => {
      busy.value = false
      activeStep.value = 2
      showToast(isZh.value ? '无线调试已连接' : 'Wireless debugging connected')
    }, 550)
  } else if (step === 2) {
    busy.value = true
    window.setTimeout(() => {
      busy.value = false
      activeStep.value = 3
      showToast(isZh.value ? '华为签名证书已生成' : 'Signing certificate ready')
    }, 600)
  } else if (step === 3) {
    busy.value = true
    busyProgress.value = 18
    timer = window.setInterval(() => {
      busyProgress.value = Math.min(100, busyProgress.value + 24)
      if (busyProgress.value >= 100) {
        if (timer !== undefined) window.clearInterval(timer)
        timer = undefined
        busy.value = false
        activeStep.value = 4
        showToast(isZh.value ? '运行环境安装完成！' : 'Runtime environment ready!')
      }
    }, 180)
  } else if (step === 4) {
    showToast(isZh.value ? '正在打开果易通 (Harmonios)…' : 'Opening Harmonios…')
  }
}
</script>

<template>
  <div class="hm-mock" :class="{ 'hm-mock--single': isSingle }">
    <!-- Phone mockup -->
    <div class="hm-phone" :aria-label="isZh ? 'ohos-installer 界面示意' : 'ohos-installer UI mockup'">
      <div class="hm-phone__screen">
        <!-- Status bar -->
        <div class="hm-phone__statusbar">
          <span>09:41</span>
          <span class="hm-phone__pill-cam" aria-hidden="true" />
          <span class="hm-phone__status-right">Wi‑Fi · 92%</span>
        </div>

        <!-- App Header -->
        <div class="hm-app__header">
          <img src="/logo.png" alt="Harmonios" class="hm-app__logo" width="24" height="24" />
          <span class="hm-app__name">{{ isZh ? '果易通安装器' : 'ohos-installer' }}</span>
          <span class="hm-app__demo-tag">MOCK</span>
        </div>

        <!-- Wizard progress pills (steps 1-3) -->
        <div v-if="activeStep <= 3" class="hm-wizard-pills">
          <button
            v-for="s in stepsMeta.slice(0, 3)"
            :key="s.id"
            type="button"
            class="hm-wpill"
            :class="{
              'is-active': activeStep === s.id,
              'is-done': activeStep > s.id
            }"
            :disabled="isSingle"
            @click="!isSingle && goStep(s.id)"
          >
            {{ activeStep > s.id ? '✓' : '' }} {{ s.pill }}
          </button>
        </div>

        <!-- Toast feedback -->
        <div v-if="statusToast" class="hm-app__toast">{{ statusToast }}</div>

        <!-- STEP 1: Connect Wireless Debugging -->
        <div v-if="activeStep === 1" class="hm-card">
          <div class="hm-card__kicker">{{ isZh ? '第 1 步 · 连接' : 'STEP 1 · CONNECT' }}</div>
          <div class="hm-card__title">{{ isZh ? '连接无线调试' : 'Connect Wireless Debugging' }}</div>
          <div class="hm-card__desc">
            {{
              isZh
                ? '填入手机「无线调试」页面显示的端口，首次连接请选择「始终信任」。'
                : 'Enter the port from Wireless debugging and tap "Always trust" when prompted.'
            }}
          </div>
          <label class="hm-field">
            <span>{{ isZh ? '调试地址' : 'Debugging Address' }}</span>
            <input v-model="addr" type="text" readonly />
          </label>
          <button
            type="button"
            class="hm-cta hm-cta--pulse"
            :disabled="busy"
            @click="handleAction(1)"
          >
            {{ busy ? (isZh ? '正在连接…' : 'Connecting…') : (isZh ? '连接无线调试' : 'Connect Wireless Debugging') }}
          </button>
          <div class="hm-tap-hint">
            <span class="hm-tap-hint__dot" />
            {{ isZh ? '点击此按钮继续' : 'Tap to continue' }}
          </div>
        </div>

        <!-- STEP 2: Huawei Account Signing -->
        <div v-else-if="activeStep === 2" class="hm-card">
          <div class="hm-status-row">
            <span class="hm-status-ok">● {{ isZh ? '已连接 127.0.0.1:37269' : 'Connected 127.0.0.1:37269' }}</span>
          </div>
          <div class="hm-card__kicker">{{ isZh ? '第 2 步 · 签名' : 'STEP 2 · SIGN' }}</div>
          <div class="hm-card__title">{{ isZh ? '登录开发者账号' : 'Sign In to Developer Account' }}</div>
          <div class="hm-card__desc">
            {{
              isZh
                ? '登录华为开发者账号以自动生成本机签名证书，统一签名运行环境与 iOS 应用。'
                : 'Sign in with your Huawei Developer account to auto-generate a local signing certificate.'
            }}
          </div>
          <div class="hm-mini-box">
            <span class="hm-mini-box__icon">🛡</span>
            <div>
              <strong>{{ isZh ? '证书仅保存在本机' : 'Certificates stay local' }}</strong>
              <small>{{ isZh ? '自动匹配当前设备 UDID' : 'Auto-matched to this device UDID' }}</small>
            </div>
          </div>
          <button
            type="button"
            class="hm-cta hm-cta--pulse"
            :disabled="busy"
            @click="handleAction(2)"
          >
            {{ busy ? (isZh ? '正在获取证书…' : 'Generating cert…') : (isZh ? '登录华为账号' : 'Sign In with Huawei Account') }}
          </button>
          <div class="hm-tap-hint">
            <span class="hm-tap-hint__dot" />
            {{ isZh ? '点击模拟完成签名' : 'Tap to simulate signing' }}
          </div>
        </div>

        <!-- STEP 3: Firmware & Runtime Setup -->
        <div v-else-if="activeStep === 3" class="hm-card">
          <div class="hm-status-row">
            <span class="hm-status-ok">● {{ isZh ? '签名证书已就绪' : 'Signing Ready' }}</span>
          </div>
          <div class="hm-card__kicker">{{ isZh ? '第 3 步 · 环境' : 'STEP 3 · SETUP' }}</div>
          <div class="hm-card__title">{{ isZh ? '安装完整运行环境' : 'Install Full Runtime Environment' }}</div>
          <div class="hm-card__desc">
            {{
              isZh
                ? '选择 iOS 27 固件（.ipsw），一次性完成系统缓存、模拟器与全部系统应用部署。'
                : 'Select an iOS 27 firmware (.ipsw) to deploy the shared cache, simulator, and system apps.'
            }}
          </div>
          <div v-if="busy" class="hm-progress">
            <div class="hm-progress__track">
              <div class="hm-progress__fill" :style="{ width: `${busyProgress}%` }" />
            </div>
            <div class="hm-progress__label">
              {{ isZh ? `正在部署运行时… ${busyProgress}%` : `Deploying runtime… ${busyProgress}%` }}
            </div>
          </div>
          <button
            type="button"
            class="hm-cta hm-cta--pulse"
            :disabled="busy"
            @click="handleAction(3)"
          >
            {{ busy ? (isZh ? '正在安装…' : 'Installing…') : (isZh ? '选择 iOS 固件 (.ipsw)' : 'Select iOS Firmware (.ipsw)') }}
          </button>
          <div class="hm-tap-hint">
            <span class="hm-tap-hint__dot" />
            {{ isZh ? '点击模拟部署完成' : 'Tap to simulate setup' }}
          </div>
        </div>

        <!-- STEP 4: Bento Home -->
        <div v-else class="hm-home">
          <div class="hm-bento-grid">
            <div class="hm-bento hm-bento--primary">
              <div class="hm-bento__top">
                <span class="hm-bento__title">{{ isZh ? '果易通环境' : 'Harmonios' }}</span>
                <span class="hm-chip-ok">{{ isZh ? '已就绪' : 'Ready' }}</span>
              </div>
              <div class="hm-bento__sub">iOS 27 · v1000854</div>
              <button type="button" class="hm-cta hm-cta--sm hm-cta--pulse" @click="handleAction(4)">
                {{ isZh ? '打开果易通' : 'Open Harmonios' }}
              </button>
            </div>

            <div class="hm-bento">
              <div class="hm-bento__top">
                <span class="hm-bento__title">{{ isZh ? '已装应用' : 'Installed Apps' }}</span>
                <span class="hm-chip-muted">iOS</span>
              </div>
              <div class="hm-bento__sub">{{ isZh ? '2 用户 · 28 系统' : '2 User · 28 System' }}</div>
              <button
                type="button"
                class="hm-btn-ghost"
                @click="showToast(isZh ? '可选择 .ipa / .tipa / .deb' : 'Pick .ipa / .tipa / .deb')"
              >
                {{ isZh ? '+ 安装应用' : '+ Install App' }}
              </button>
            </div>
          </div>

          <div class="hm-feature-card">
            <div class="hm-feature-card__title">
              {{ isZh ? '性能与系统特性' : 'Performance & Features' }}
            </div>
            <button type="button" class="hm-toggle-row" @click="wallpaperOn = !wallpaperOn">
              <span>{{ isZh ? '动态壁纸' : 'Live Wallpaper' }}</span>
              <span class="hm-switch" :class="{ 'is-on': wallpaperOn }"><i /></span>
            </button>
            <button type="button" class="hm-toggle-row" @click="widgetsOn = !widgetsOn">
              <span>{{ isZh ? '桌面小组件' : 'Home Widgets' }}</span>
              <span class="hm-switch" :class="{ 'is-on': widgetsOn }"><i /></span>
            </button>
            <div class="hm-model-row">
              <span>{{ isZh ? '模拟设备机型' : 'Simulated Device' }}</span>
              <small>iPhone 17 Pro ›</small>
            </div>
          </div>
        </div>

        <div class="hm-phone__homebar" aria-hidden="true" />
      </div>
    </div>

    <!-- Side guide panel (only in interactive mode) -->
    <div v-if="!isSingle" class="hm-guide">
      <div class="hm-guide__nav">
        <button
          v-for="s in stepsMeta"
          :key="s.id"
          type="button"
          class="hm-guide__tab"
          :class="{ 'is-active': activeStep === s.id }"
          @click="goStep(s.id)"
        >
          {{ s.pill }}
        </button>
      </div>

      <div class="hm-guide__body">
        <div class="hm-guide__eyebrow">{{ currentMeta.where }}</div>
        <h4 class="hm-guide__title">{{ currentMeta.title }}</h4>
        <p class="hm-guide__desc">{{ currentMeta.hint }}</p>

        <div class="hm-guide__controls">
          <button
            type="button"
            class="hm-gbtn"
            :disabled="activeStep === 1"
            @click="goStep((activeStep - 1) as StepNum)"
          >
            {{ isZh ? '← 上一步' : '← Back' }}
          </button>
          <button
            v-if="activeStep < 4"
            type="button"
            class="hm-gbtn hm-gbtn--primary"
            @click="goStep((activeStep + 1) as StepNum)"
          >
            {{ isZh ? '下一步 →' : 'Next →' }}
          </button>
          <button v-else type="button" class="hm-gbtn hm-gbtn--primary" @click="goStep(1)">
            {{ isZh ? '↻ 重新演示' : '↻ Replay' }}
          </button>
        </div>
      </div>

      <div class="hm-guide__note">
        {{
          isZh
            ? '提示：此为 HTML/CSS 交互示意图，可直接点击手机画面内的高亮按钮体验每一步操作。'
            : 'Tip: This is an interactive HTML/CSS mock. Click the highlighted button inside the phone to step through the flow.'
        }}
      </div>
    </div>
  </div>
</template>

<style scoped>
.hm-mock {
  display: grid;
  grid-template-columns: 272px minmax(0, 1fr);
  gap: 24px;
  align-items: center;
  margin: 22px 0;
  padding: 20px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 18px;
  background: color-mix(in srgb, var(--vp-c-bg-soft) 72%, transparent);
}

.hm-mock--single {
  display: flex;
  justify-content: center;
  padding: 18px;
  margin: 14px 0 20px;
}

.hm-phone {
  width: 272px;
  max-width: 100%;
  padding: 8px;
  border-radius: 34px;
  border: 1px solid rgba(148, 163, 184, 0.35);
  background: linear-gradient(160deg, #1b2430 0%, #0d131a 100%);
  box-shadow: 0 20px 44px rgba(0, 0, 0, 0.28);
}

.hm-phone__screen {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-height: 410px;
  padding: 10px 12px 14px;
  border-radius: 26px;
  color: #edf5f8;
  background:
    radial-gradient(circle at 80% 0%, rgba(45, 212, 191, 0.16), transparent 46%),
    linear-gradient(180deg, #0b1623 0%, #0e1c2b 100%);
  overflow: hidden;
  font-size: 12px;
}

.hm-phone__statusbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 9px;
  font-weight: 600;
  color: rgba(226, 238, 244, 0.78);
  padding: 0 4px;
}

.hm-phone__pill-cam {
  width: 44px;
  height: 11px;
  border-radius: 999px;
  background: #02060b;
}

.hm-phone__status-right {
  font-size: 8.5px;
  letter-spacing: 0.01em;
}

.hm-app__header {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 2px 2px 0;
}

.hm-app__logo {
  border-radius: 7px;
}

.hm-app__name {
  font-size: 13px;
  font-weight: 700;
  color: #f8fafc;
}

.hm-app__demo-tag {
  margin-left: auto;
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 8px;
  font-weight: 700;
  letter-spacing: 0.08em;
  color: #5eead4;
  background: rgba(45, 212, 191, 0.14);
}

.hm-wizard-pills {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 5px;
}

.hm-wpill {
  border: 1px solid rgba(148, 163, 184, 0.22);
  border-radius: 999px;
  padding: 4px 2px;
  font-size: 9.5px;
  font-weight: 600;
  color: #94a3b8;
  background: rgba(15, 23, 42, 0.55);
  cursor: pointer;
  white-space: nowrap;
}

.hm-wpill:disabled {
  cursor: default;
}

.hm-wpill.is-active {
  color: #041c22;
  border-color: transparent;
  background: linear-gradient(115deg, #54cdd9, #52dfb1);
}

.hm-wpill.is-done {
  color: #5eead4;
  border-color: rgba(94, 234, 212, 0.35);
  background: rgba(45, 212, 191, 0.1);
}

.hm-app__toast {
  padding: 5px 9px;
  border-radius: 10px;
  font-size: 10px;
  font-weight: 600;
  color: #062820;
  background: #6ee7b7;
  text-align: center;
}

.hm-card,
.hm-bento,
.hm-feature-card {
  border: 1px solid rgba(148, 163, 184, 0.18);
  border-radius: 16px;
  padding: 13px;
  background: rgba(17, 30, 44, 0.88);
}

.hm-card {
  display: flex;
  flex-direction: column;
  gap: 9px;
  flex: 1;
}

.hm-status-row {
  display: flex;
}

.hm-status-ok {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 9px;
  font-weight: 600;
  color: #6ee7b7;
  background: rgba(16, 185, 129, 0.16);
}

.hm-card__kicker {
  font-size: 8.5px;
  font-weight: 700;
  letter-spacing: 0.1em;
  color: #5eead4;
}

.hm-card__title {
  font-size: 14px;
  font-weight: 700;
  line-height: 1.3;
  color: #f8fafc;
}

.hm-card__desc {
  font-size: 10.5px;
  line-height: 1.55;
  color: #9cb3c4;
}

.hm-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin-top: 2px;
}

.hm-field span {
  font-size: 9px;
  color: #94a3b8;
}

.hm-field input {
  width: 100%;
  padding: 7px 9px;
  border: 1px solid rgba(94, 234, 212, 0.35);
  border-radius: 10px;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11px;
  color: #e2f5f3;
  background: rgba(4, 14, 24, 0.72);
}

.hm-mini-box {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 9px;
  border-radius: 10px;
  background: rgba(4, 14, 24, 0.55);
  border: 1px solid rgba(148, 163, 184, 0.15);
}

.hm-mini-box__icon {
  font-size: 14px;
}

.hm-mini-box strong {
  display: block;
  font-size: 10.5px;
  color: #f1f5f9;
}

.hm-mini-box small {
  display: block;
  font-size: 9px;
  color: #94a3b8;
}

.hm-progress {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.hm-progress__track {
  height: 6px;
  border-radius: 999px;
  background: rgba(148, 163, 184, 0.2);
  overflow: hidden;
}

.hm-progress__fill {
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, #38bdf8, #34d399);
  transition: width 160ms ease;
}

.hm-progress__label {
  font-size: 9.5px;
  color: #7dd3fc;
}

.hm-cta {
  margin-top: auto;
  width: 100%;
  padding: 9px 10px;
  border: none;
  border-radius: 11px;
  font-size: 11.5px;
  font-weight: 700;
  color: #041c22;
  background: linear-gradient(115deg, #54cdd9, #52dfb1);
  cursor: pointer;
}

.hm-cta--sm {
  padding: 6px 8px;
  font-size: 10px;
  border-radius: 8px;
}

.hm-cta--pulse {
  box-shadow: 0 0 0 2px rgba(82, 223, 177, 0.35), 0 6px 18px rgba(45, 212, 191, 0.25);
}

.hm-cta:disabled {
  opacity: 0.72;
  cursor: default;
}

.hm-tap-hint {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  font-size: 9px;
  color: #5eead4;
}

.hm-tap-hint__dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: #5eead4;
  animation: hm-blink 1.5s ease-in-out infinite;
}

.hm-home {
  display: flex;
  flex-direction: column;
  gap: 9px;
  flex: 1;
}

.hm-bento-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
}

.hm-bento {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px;
  border-radius: 14px;
}

.hm-bento--primary {
  border-color: rgba(82, 223, 177, 0.32);
}

.hm-bento__top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
}

.hm-bento__title {
  font-size: 10.5px;
  font-weight: 700;
  color: #f8fafc;
}

.hm-bento__sub {
  font-size: 9px;
  color: #94a3b8;
  margin-bottom: 2px;
}

.hm-chip-ok,
.hm-chip-muted {
  padding: 1px 5px;
  border-radius: 999px;
  font-size: 7.5px;
  font-weight: 700;
  white-space: nowrap;
}

.hm-chip-ok {
  color: #6ee7b7;
  background: rgba(16, 185, 129, 0.16);
}

.hm-chip-muted {
  color: #cbd5e1;
  background: rgba(148, 163, 184, 0.18);
}

.hm-btn-ghost {
  margin-top: auto;
  width: 100%;
  padding: 6px 6px;
  border: 1px solid rgba(148, 163, 184, 0.25);
  border-radius: 8px;
  font-size: 10px;
  font-weight: 600;
  color: #e2e8f0;
  background: rgba(30, 41, 59, 0.65);
  cursor: pointer;
}

.hm-feature-card {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 11px;
}

.hm-feature-card__title {
  font-size: 10px;
  font-weight: 700;
  color: #cbd5e1;
}

.hm-toggle-row,
.hm-model-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 10.5px;
  color: #e2e8f0;
  background: transparent;
  border: none;
  padding: 2px 0;
  cursor: pointer;
}

.hm-model-row {
  cursor: default;
  border-top: 1px solid rgba(148, 163, 184, 0.14);
  padding-top: 7px;
}

.hm-model-row small {
  color: #5eead4;
  font-size: 10px;
}

.hm-switch {
  position: relative;
  width: 28px;
  height: 16px;
  border-radius: 999px;
  background: rgba(148, 163, 184, 0.35);
  transition: background 150ms ease;
}

.hm-switch i {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: #fff;
  transition: transform 150ms ease;
}

.hm-switch.is-on {
  background: #2dd4bf;
}

.hm-switch.is-on i {
  transform: translateX(12px);
}

.hm-phone__homebar {
  width: 78px;
  height: 3.5px;
  margin: auto auto 0;
  border-radius: 999px;
  background: rgba(226, 232, 240, 0.38);
}

/* Guide column */
.hm-guide {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.hm-guide__nav {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.hm-guide__tab {
  padding: 6px 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--vp-c-text-2);
  background: var(--vp-c-bg);
  cursor: pointer;
}

.hm-guide__tab.is-active {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
}

.hm-guide__eyebrow {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11px;
  color: var(--vp-c-brand-1);
}

.hm-guide__title {
  margin: 6px 0 0 !important;
  font-size: 20px !important;
  font-weight: 700;
  line-height: 1.3;
}

.hm-guide__desc {
  margin: 8px 0 0 !important;
  color: var(--vp-c-text-2);
  font-size: 14px;
  line-height: 1.75;
}

.hm-guide__controls {
  display: flex;
  gap: 8px;
  margin-top: 14px;
}

.hm-gbtn {
  padding: 7px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-1);
  background: var(--vp-c-bg);
  cursor: pointer;
}

.hm-gbtn:disabled {
  opacity: 0.45;
  cursor: default;
}

.hm-gbtn--primary {
  border-color: transparent;
  color: #041c22;
  background: linear-gradient(115deg, #54cdd9, #52dfb1);
}

.hm-guide__note {
  padding-top: 10px;
  border-top: 1px solid var(--vp-c-divider);
  color: var(--vp-c-text-3);
  font-size: 12px;
  line-height: 1.6;
}

@keyframes hm-blink {
  0%, 100% { opacity: 1; transform: scale(1); }
  50% { opacity: 0.4; transform: scale(0.8); }
}

@media (max-width: 720px) {
  .hm-mock {
    grid-template-columns: 1fr;
    justify-items: center;
  }

  .hm-guide {
    width: 100%;
  }
}

@media (prefers-reduced-motion: reduce) {
  .hm-tap-hint__dot {
    animation: none;
  }
}
</style>

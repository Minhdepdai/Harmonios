<template>
  <div
    class="runtime-visual"
    role="img"
    aria-label="iOS 应用通过 Harmonios AOT 运行时连接 HarmonyOS 的示意图"
  >
    <div class="visual-grid" aria-hidden="true" />
    <div class="visual-glow visual-glow--one" aria-hidden="true" />
    <div class="visual-glow visual-glow--two" aria-hidden="true" />

    <div class="visual-label">
      <span class="visual-label__mark" />
      HARMONIOS / RUNTIME
      <span class="visual-label__version">01</span>
    </div>

    <div class="orbit orbit--outer" aria-hidden="true">
      <i class="orbit__satellite" />
    </div>
    <div class="orbit orbit--inner" aria-hidden="true" />

    <div class="platform-card platform-card--ios">
      <span class="platform-card__icon">
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <rect x="3.5" y="3.5" width="7" height="7" rx="2" />
          <rect x="13.5" y="3.5" width="7" height="7" rx="2" />
          <rect x="3.5" y="13.5" width="7" height="7" rx="2" />
          <rect x="13.5" y="13.5" width="7" height="7" rx="2" />
        </svg>
      </span>
      <span class="platform-card__copy">
        <strong>iOS App</strong>
        <small>Mach-O · ARM64</small>
      </span>
    </div>

    <div class="platform-card platform-card--harmony">
      <span class="platform-card__icon platform-card__icon--mint">
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path d="m12 2.8 9.2 9.2-9.2 9.2L2.8 12 12 2.8Z" />
          <path d="m12 7.2 4.8 4.8-4.8 4.8L7.2 12 12 7.2Z" />
        </svg>
      </span>
      <span class="platform-card__copy">
        <strong>HarmonyOS</strong>
        <small>Native · ArkUI</small>
      </span>
    </div>

    <div class="connector connector--left" aria-hidden="true"><i /></div>
    <div class="connector connector--right" aria-hidden="true"><i /></div>

    <div class="core">
      <div class="core__halo" aria-hidden="true" />
      <div class="core__ring" aria-hidden="true" />
      <img class="core__logo" src="/logo.png" alt="" width="116" height="116" />
    </div>

    <div class="core-caption">
      <span />
      AOT COMPATIBILITY LAYER
    </div>

    <div class="floating-tag floating-tag--left">
      <span class="floating-tag__dot" />
      Darwin ABI
    </div>
    <div class="floating-tag floating-tag--right">Rust + Native</div>

    <div class="terminal-card">
      <div class="terminal-card__bar">
        <div class="terminal-card__dots" aria-hidden="true">
          <i /><i /><i />
        </div>
        <span>quick-start — zsh</span>
        <span class="terminal-card__badge">CLI</span>
      </div>
      <div class="terminal-card__code">
        <span class="terminal-card__prompt">❯</span>
        harmonios inspect <span>App.ipa</span>
      </div>
      <div class="terminal-card__result">
        <span class="terminal-card__check">✓</span>
        Mach-O / ARM64
        <span class="terminal-card__divider" />
        inspect · analyze · run
      </div>
    </div>
  </div>
</template>

<style scoped>
.runtime-visual {
  --visual-line: rgba(141, 202, 222, 0.15);
  position: relative;
  isolation: isolate;
  width: 100%;
  max-width: 460px;
  height: 450px;
  margin: 0 auto;
  overflow: hidden;
  border: 1px solid rgba(137, 206, 225, 0.16);
  border-radius: 32px;
  color: #e8f8fb;
  background:
    radial-gradient(circle at 50% 30%, rgba(19, 184, 199, 0.12), transparent 38%),
    linear-gradient(145deg, #0d1b2a 0%, #091521 52%, #07111c 100%);
  box-shadow:
    0 36px 80px rgba(3, 15, 27, 0.28),
    inset 0 1px 0 rgba(255, 255, 255, 0.05);
}

.visual-grid {
  position: absolute;
  inset: 0;
  z-index: -1;
  opacity: 0.38;
  background-image:
    linear-gradient(var(--visual-line) 1px, transparent 1px),
    linear-gradient(90deg, var(--visual-line) 1px, transparent 1px);
  background-size: 38px 38px;
  mask-image: linear-gradient(to bottom, black, transparent 76%);
}

.visual-glow {
  position: absolute;
  z-index: -1;
  width: 220px;
  height: 220px;
  border-radius: 50%;
  filter: blur(55px);
  pointer-events: none;
}

.visual-glow--one {
  top: -110px;
  right: -80px;
  background: rgba(30, 218, 176, 0.18);
}

.visual-glow--two {
  bottom: -140px;
  left: -100px;
  background: rgba(0, 145, 255, 0.2);
}

.visual-label {
  position: absolute;
  top: 24px;
  left: 26px;
  right: 26px;
  display: flex;
  align-items: center;
  gap: 8px;
  color: #88a8b7;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 9px;
  font-weight: 600;
  letter-spacing: 0.16em;
}

.visual-label__mark {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: #48e3b5;
  box-shadow: 0 0 12px rgba(72, 227, 181, 0.8);
}

.visual-label__version {
  margin-left: auto;
  color: #577381;
}

.orbit {
  position: absolute;
  top: 160px;
  left: 50%;
  z-index: -1;
  border: 1px solid rgba(101, 203, 214, 0.13);
  border-radius: 50%;
  transform: translate(-50%, -50%) rotate(-16deg);
}

.orbit--outer {
  width: 276px;
  height: 276px;
  border-style: dashed;
  animation: orbit-spin 32s linear infinite;
}

.orbit--inner {
  width: 208px;
  height: 208px;
  border-color: rgba(101, 203, 214, 0.09);
  transform: translate(-50%, -50%) rotate(24deg) scaleY(0.72);
}

.orbit__satellite {
  position: absolute;
  top: 38px;
  right: 30px;
  width: 7px;
  height: 7px;
  border: 2px solid #0d1b2a;
  border-radius: 50%;
  background: #28cfe0;
  box-shadow: 0 0 16px rgba(40, 207, 224, 0.8);
}

.platform-card {
  position: absolute;
  top: 72px;
  z-index: 3;
  display: flex;
  align-items: center;
  gap: 10px;
  width: 154px;
  padding: 11px 12px;
  border: 1px solid rgba(156, 218, 229, 0.15);
  border-radius: 15px;
  background: rgba(14, 32, 47, 0.86);
  box-shadow: 0 12px 30px rgba(0, 5, 12, 0.22);
  backdrop-filter: blur(14px);
}

.platform-card--ios {
  left: 22px;
  animation: float-card 6s ease-in-out infinite;
}

.platform-card--harmony {
  right: 22px;
  animation: float-card 6s 1.2s ease-in-out infinite;
}

.platform-card__icon {
  display: grid;
  flex: 0 0 auto;
  width: 30px;
  height: 30px;
  place-items: center;
  border: 1px solid rgba(65, 194, 236, 0.2);
  border-radius: 9px;
  color: #55c7f2;
  background: rgba(33, 163, 218, 0.09);
}

.platform-card__icon--mint {
  border-color: rgba(80, 224, 177, 0.2);
  color: #55dfae;
  background: rgba(55, 207, 158, 0.08);
}

.platform-card__icon svg {
  width: 17px;
  height: 17px;
  stroke: currentColor;
  stroke-width: 1.5;
}

.platform-card__copy {
  display: flex;
  min-width: 0;
  flex-direction: column;
  gap: 3px;
}

.platform-card__copy strong {
  color: #edf9fb;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.01em;
}

.platform-card__copy small {
  color: #7896a5;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 8px;
  white-space: nowrap;
}

.core {
  position: absolute;
  top: 105px;
  left: 50%;
  z-index: 2;
  display: grid;
  width: 116px;
  height: 116px;
  place-items: center;
  transform: translateX(-50%);
  animation: core-float 7s ease-in-out infinite;
}

.core__logo {
  position: relative;
  z-index: 2;
  width: 116px;
  height: 116px;
  border: 1px solid rgba(136, 235, 222, 0.22);
  border-radius: 28px;
  box-shadow:
    0 18px 45px rgba(0, 8, 17, 0.48),
    0 0 42px rgba(33, 206, 192, 0.12);
}

.core__halo {
  position: absolute;
  inset: -28px;
  border-radius: 50%;
  background: rgba(29, 215, 190, 0.16);
  filter: blur(30px);
}

.core__ring {
  position: absolute;
  inset: -10px;
  border: 1px solid rgba(107, 232, 213, 0.18);
  border-radius: 34px;
  transform: rotate(8deg);
}

.core-caption {
  position: absolute;
  top: 240px;
  left: 50%;
  display: flex;
  align-items: center;
  gap: 7px;
  color: #718e9b;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 8px;
  letter-spacing: 0.14em;
  white-space: nowrap;
  transform: translateX(-50%);
}

.core-caption span {
  width: 13px;
  height: 1px;
  background: #2dbfa8;
}

.connector {
  position: absolute;
  top: 152px;
  z-index: 1;
  width: 55px;
  height: 1px;
  overflow: hidden;
  background: linear-gradient(90deg, transparent, rgba(65, 204, 213, 0.45), transparent);
}

.connector--left {
  left: 132px;
  transform: rotate(20deg);
}

.connector--right {
  right: 132px;
  transform: rotate(-20deg);
}

.connector i {
  display: block;
  width: 16px;
  height: 1px;
  background: #8ff9dc;
  box-shadow: 0 0 7px #49d9ce;
  animation: data-flow 2.8s ease-in-out infinite;
}

.floating-tag {
  position: absolute;
  top: 284px;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 9px;
  border: 1px solid rgba(144, 202, 217, 0.11);
  border-radius: 999px;
  color: #7796a4;
  background: rgba(12, 28, 42, 0.64);
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 8px;
}

.floating-tag--left {
  left: 62px;
}

.floating-tag--right {
  right: 62px;
}

.floating-tag__dot {
  width: 4px;
  height: 4px;
  border-radius: 50%;
  background: #36c9b1;
}

.terminal-card {
  position: absolute;
  right: 24px;
  bottom: 24px;
  left: 24px;
  overflow: hidden;
  border: 1px solid rgba(140, 205, 220, 0.15);
  border-radius: 16px;
  background: rgba(5, 15, 25, 0.86);
  box-shadow: 0 18px 35px rgba(0, 5, 12, 0.32);
  backdrop-filter: blur(16px);
}

.terminal-card__bar {
  display: flex;
  align-items: center;
  height: 33px;
  padding: 0 12px;
  border-bottom: 1px solid rgba(140, 205, 220, 0.09);
  color: #5f7c8b;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 8px;
}

.terminal-card__dots {
  display: flex;
  gap: 4px;
  margin-right: 10px;
}

.terminal-card__dots i {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: #36515e;
}

.terminal-card__dots i:first-child {
  background: #397e7a;
}

.terminal-card__badge {
  margin-left: auto;
  padding: 2px 5px;
  border: 1px solid rgba(69, 208, 176, 0.16);
  border-radius: 4px;
  color: #54ac99;
  font-size: 7px;
  letter-spacing: 0.08em;
}

.terminal-card__code {
  padding: 15px 15px 8px;
  color: #c3dbe3;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11px;
  white-space: nowrap;
}

.terminal-card__code > span:last-child {
  color: #65dabf;
}

.terminal-card__prompt {
  margin-right: 8px;
  color: #35b8ec;
}

.terminal-card__result {
  display: flex;
  align-items: center;
  padding: 0 15px 14px;
  color: #567481;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 8px;
}

.terminal-card__check {
  margin-right: 6px;
  color: #47d4a7;
}

.terminal-card__divider {
  width: 1px;
  height: 9px;
  margin: 0 9px;
  background: #263e4a;
}

@keyframes orbit-spin {
  to { transform: translate(-50%, -50%) rotate(344deg); }
}

@keyframes float-card {
  0%, 100% { transform: translateY(0); }
  50% { transform: translateY(-5px); }
}

@keyframes core-float {
  0%, 100% { transform: translate(-50%, 0); }
  50% { transform: translate(-50%, -4px); }
}

@keyframes data-flow {
  0% { transform: translateX(-18px); opacity: 0; }
  30%, 70% { opacity: 1; }
  100% { transform: translateX(58px); opacity: 0; }
}

@media (max-width: 639px) {
  .runtime-visual {
    height: 390px;
    border-radius: 26px;
  }

  .visual-label {
    top: 20px;
    right: 20px;
    left: 20px;
  }

  .platform-card {
    top: 62px;
    width: 130px;
    padding: 9px;
    gap: 7px;
  }

  .platform-card--ios { left: 14px; }
  .platform-card--harmony { right: 14px; }
  .platform-card__icon { width: 25px; height: 25px; }
  .platform-card__copy strong { font-size: 10px; }
  .platform-card__copy small { font-size: 7px; }

  .core {
    top: 101px;
    width: 94px;
    height: 94px;
  }

  .core__logo {
    width: 94px;
    height: 94px;
    border-radius: 23px;
  }

  .core__ring { border-radius: 28px; }
  .orbit { top: 150px; }
  .orbit--outer { width: 238px; height: 238px; }
  .orbit--inner { width: 180px; height: 180px; }
  .core-caption { top: 213px; font-size: 7px; }
  .connector { display: none; }
  .floating-tag { top: 246px; }
  .floating-tag--left { left: 44px; }
  .floating-tag--right { right: 44px; }

  .terminal-card {
    right: 16px;
    bottom: 16px;
    left: 16px;
  }

  .terminal-card__code { font-size: 10px; }
}

@media (prefers-reduced-motion: reduce) {
  .orbit--outer,
  .platform-card,
  .core,
  .connector i {
    animation: none;
  }
}
</style>

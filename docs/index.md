---
layout: home
pageClass: landing-page

title: Harmonios 果易通
titleTemplate: 跨越系统，原生抵达

hero:
  name: Harmonios · 果易通
  text: 跨越系统，<br>原生抵达。
  tagline: 在 HarmonyOS 6.0+ 上原生运行 ARM64 iOS 应用。<br>下载果易通安装器（ohos-installer），其余步骤全部在手机上完成。
  actions:
    - theme: brand
      text: 下载安装器
      link: /download
    - theme: alt
      text: 快速上手
      link: /quick-start
    - theme: alt
      text: 加入 Swarm It
      link: /swarm-it

features:
  - title: 上手超简单：打开安装器就搞定
    details: 只需要把果易通安装器（ohos-installer）装到手机上，点开它，连接无线调试、签名、导入固件和 IPA 全程都在手机端完成。
  - title: 原生 ARM64 执行，而非传统模拟
    details: 将 Mach-O 与系统共享缓存封装为 HarmonyOS 签名 ELF，配合 Rust Darwin 内核与 Metal → Vulkan 管线直接跑在真机硬件上。
  - title: 「Swarm It」开源共建
    details: 遇到卡顿、闪退或新 GPU 机型？复制我们的 AI 提示词，用 tools/converter 与 tools/inspector 定位并提交 PR，一起把果易通越做越强！
---

<section style="max-width:1152px;margin:56px auto 24px;padding:0 24px;">
  <h2 style="text-align:center;font-size:26px;font-weight:700;letter-spacing:-0.02em;margin-bottom:10px;">真机运行实拍</h2>
  <p style="text-align:center;color:var(--vp-c-text-2);font-size:15px;margin-bottom:24px;">
    直接截取自 HarmonyOS 真机录屏：从果易通安装器到 iOS 27 桌面、资源库、设置与计算器。
  </p>
  <img
    src="/showcase-grid.png"
    alt="Harmonios 果易通鸿蒙真机实拍展示"
    style="width:100%;border-radius:20px;border:1px solid var(--vp-c-divider);box-shadow:0 24px 60px rgba(0,0,0,0.28);"
  />
</section>

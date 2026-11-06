import { defineConfig } from 'vitepress'

export default defineConfig({
  lang: 'zh-CN',
  title: 'Harmonios',
  description: '在 HarmonyOS 设备上原生执行 ARM64 iOS 应用的 AOT 兼容层与 Darwin 运行时。',
  cleanUrls: true,
  lastUpdated: true,

  // Keep engineering notes in the repository without publishing them yet.
  srcExclude: ['**/!(index|quick-start).md'],

  head: [
    ['link', { rel: 'icon', type: 'image/png', href: '/logo.png' }],
    ['meta', { name: 'theme-color', content: '#08111f' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'Harmonios — 跨越系统，原生抵达' }],
    ['meta', { property: 'og:description', content: '面向 HarmonyOS 的 ARM64 iOS 应用 AOT 兼容层与 Darwin 运行时。' }],
    ['meta', { property: 'og:image', content: '/logo.png' }]
  ],

  themeConfig: {
    logo: {
      src: '/logo.png',
      alt: 'Harmonios'
    },
    siteTitle: 'Harmonios',

    nav: [
      { text: 'Quick Start', link: '/quick-start', activeMatch: '^/quick-start' }
    ],

    sidebar: [
      {
        text: '开始使用',
        items: [
          { text: 'Quick Start', link: '/quick-start' }
        ]
      }
    ],

    socialLinks: [
      { icon: 'github', link: 'https://github.com/oboard/Harmonios' }
    ],

    search: {
      provider: 'local'
    },

    outline: {
      level: [2, 3],
      label: '本页目录'
    },

    docFooter: {
      prev: '上一篇',
      next: '下一篇'
    },

    lastUpdated: {
      text: '最后更新'
    },

    editLink: {
      pattern: 'https://github.com/oboard/Harmonios/edit/main/docs/:path',
      text: '在 GitHub 上编辑此页'
    },

    footer: {
      message: 'Built for the space between platforms.',
      copyright: 'Copyright © 2026 Harmonios contributors'
    },

    externalLinkIcon: true
  }
})

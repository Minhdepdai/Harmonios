import { defineConfig } from 'vitepress'

const SITE_URL = 'https://harmonios.oboard.fun'
const REPO_URL = 'https://github.com/oboard/Harmonios'

export default defineConfig({
  title: 'Harmonios',
  cleanUrls: true,
  lastUpdated: true,

  // Only publish curated website docs; keep internal engineering logs in repo.
  srcExclude: [
    'archive/**',
    'branding/**',
    '**/!(index|quick-start|download|swarm-it).md'
  ],

  head: [
    ['link', { rel: 'icon', type: 'image/png', href: '/logo.png' }],
    ['link', { rel: 'apple-touch-icon', href: '/logo.png' }],
    ['meta', { name: 'theme-color', content: '#08111b' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:url', content: SITE_URL }],
    ['meta', { property: 'og:image', content: `${SITE_URL}/logo.png` }]
  ],

  sitemap: {
    hostname: SITE_URL
  },

  locales: {
    root: {
      label: '简体中文',
      lang: 'zh-CN',
      title: 'Harmonios 果易通',
      description: '基于同一套原生 ARM64 核心架构，在 HarmonyOS 6.0+ 与 Android 上运行 iOS 应用的开源兼容层运行时。',
      head: [
        ['meta', { property: 'og:title', content: 'Harmonios 果易通 — 跨越系统，原生抵达' }],
        ['meta', { property: 'og:description', content: '一套底层核心同时驱动 HarmonyOS（主平台）与 Android（ARM64），原生运行 iOS 应用。' }]
      ],
      themeConfig: {
        nav: [
          { text: '快速上手', link: '/quick-start', activeMatch: '^/quick-start' },
          { text: '下载', link: '/download', activeMatch: '^/download' },
          { text: 'Swarm It', link: '/swarm-it', activeMatch: '^/swarm-it' }
        ],
        sidebar: [
          {
            text: '开始使用',
            items: [
              { text: '快速上手（Getting Started）', link: '/quick-start' },
              { text: '下载中心（Download）', link: '/download' }
            ]
          },
          {
            text: '开源共建',
            items: [
              { text: '「Swarm It」计划', link: '/swarm-it' }
            ]
          }
        ],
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
          pattern: `${REPO_URL}/edit/main/docs/:path`,
          text: '在 GitHub 上编辑此页'
        },
        langMenuLabel: '切换语言',
        returnToTopLabel: '回到顶部',
        sidebarMenuLabel: '菜单',
        darkModeSwitchLabel: '外观',
        footer: {
          message: '「Swarm It」开源计划 · <a href="https://afdian.com/a/oboard" target="_blank" rel="noreferrer">在爱发电支持作者</a>',
          copyright: 'Copyright (C) 2026 the Harmonios authors (each commit\'s author, in the git history).'
        }
      }
    },

    en: {
      label: 'English',
      lang: 'en-US',
      link: '/en/',
      title: 'Harmonios',
      description: 'An open-source native ARM64 iOS compatibility runtime for HarmonyOS 6.0+ and Android on one shared core.',
      head: [
        ['meta', { property: 'og:title', content: 'Harmonios — Native iOS Runtime for HarmonyOS & Android' }],
        ['meta', { property: 'og:description', content: 'Run ARM64 iOS apps natively on HarmonyOS (primary) and Android with one shared Rust/C++20 core.' }]
      ],
      themeConfig: {
        nav: [
          { text: 'Getting Started', link: '/en/quick-start', activeMatch: '^/en/quick-start' },
          { text: 'Download', link: '/en/download', activeMatch: '^/en/download' },
          { text: 'Swarm It', link: '/en/swarm-it', activeMatch: '^/en/swarm-it' }
        ],
        sidebar: [
          {
            text: 'Guide',
            items: [
              { text: 'Getting Started', link: '/en/quick-start' },
              { text: 'Download', link: '/en/download' }
            ]
          },
          {
            text: 'Contribute',
            items: [
              { text: 'Swarm It Initiative', link: '/en/swarm-it' }
            ]
          }
        ],
        outline: {
          level: [2, 3],
          label: 'On this page'
        },
        docFooter: {
          prev: 'Previous page',
          next: 'Next page'
        },
        lastUpdated: {
          text: 'Last updated'
        },
        editLink: {
          pattern: `${REPO_URL}/edit/main/docs/:path`,
          text: 'Edit this page on GitHub'
        },
        footer: {
          message: 'Swarm It Initiative · <a href="https://afdian.com/a/oboard" target="_blank" rel="noreferrer">Sponsor on Afdian</a>',
          copyright: 'Copyright (C) 2026 the Harmonios authors (each commit\'s author, in the git history).'
        }
      }
    }
  },

  themeConfig: {
    logo: {
      src: '/logo.png',
      alt: 'Harmonios'
    },
    siteTitle: 'Harmonios',

    socialLinks: [
      { icon: 'github', link: REPO_URL }
    ],

    search: {
      provider: 'local'
    },

    externalLinkIcon: true
  }
})

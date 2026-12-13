import { defineConfig } from 'vitepress'
import llmstxt from 'vitepress-plugin-llms'
import { withMermaid } from 'vitepress-plugin-mermaid'

export default withMermaid(defineConfig({
  title: 'OXAP',
  description: 'A draft public-domain protocol between whatever drives an agent and whatever runs it.',
  head: [['link', { rel: 'icon', href: "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' fill='%231a2bc3'/%3E%3Cpath d='M0 16h32M10 16V7M22 16v9' stroke='%23f5f6fb' stroke-width='3'/%3E%3Ccircle cx='10' cy='7' r='3' fill='%23ffd21f'/%3E%3C/svg%3E" }]],
  base: '/oxap/',
  srcDir: '.content',
  cleanUrls: false,
  lastUpdated: false,
  markdown: { config(md) { md.set({ html: false }) } },
  transformHead({ assets }) {
    const font = assets.find(file => /recursive-latin-mono-normal\.[\w-]+\.woff2$/.test(file))
    return font ? [['link', { rel: 'preload', href: font, as: 'font', type: 'font/woff2', crossorigin: '' }]] : []
  },
  vite: { optimizeDeps: { include: ['mermaid'] }, plugins: [llmstxt({ injectLLMHint: false })] },
  themeConfig: {
    siteTitle: 'OXAP',
    nav: [
      { text: 'Start', link: '/start.html' },
      { text: 'Concepts', link: '/concepts.html' },
      { text: 'Protocol reference', link: '/reference.html' },
      { text: 'SDKs', link: '/sdks.html' },
      { text: 'Decisions', link: '/decisions.html' },
      { text: 'Drafts', link: '/drafts.html' }
    ],
    sidebar: [
      { text: 'Read OXAP', items: [
        { text: 'Start', link: '/start.html' },
        { text: 'Concepts', link: '/concepts.html' },
        { text: 'Protocol reference', link: '/reference.html' },
        { text: 'SDKs', link: '/sdks.html' },
        { text: 'Decisions', link: '/decisions.html' },
        { text: 'Drafts', link: '/drafts.html' },
        { text: 'Open conflicts', link: '/conflicts' }
      ] }
    ],
    search: { provider: 'local' },
    socialLinks: [{ icon: 'github', link: 'https://github.com/lsm/oxap' }],
    footer: { message: 'OXAP is dedicated to the public domain under CC0.' }
  }
}))

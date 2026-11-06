<script setup lang="ts">
import DefaultTheme from 'vitepress/theme'
import HeroVisual from './components/HeroVisual.vue'

const { Layout } = DefaultTheme
</script>

<template>
  <Layout>
    <template #home-hero-info-before>
      <div class="hero-eyebrow">
        <span class="hero-eyebrow__dot" />
        AOT RUNTIME FOR HARMONYOS
      </div>
    </template>

    <template #home-hero-image>
      <HeroVisual />
    </template>

    <template #home-hero-actions-after>
      <div class="hero-footnote">
        <span class="hero-footnote__line" />
        Experimental by design. Open source by nature.
      </div>
    </template>
  </Layout>
</template>

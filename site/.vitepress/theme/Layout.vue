<script setup>
import DefaultTheme from 'vitepress/theme-without-fonts'
import Home from './home/Home.vue'

const { Layout } = DefaultTheme
</script>

<template>
  <Layout>
    <template #home-hero-before>
      <Home />
    </template>
  </Layout>
</template>

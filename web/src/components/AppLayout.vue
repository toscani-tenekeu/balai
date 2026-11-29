<script setup lang="ts">
import { useColorMode } from '@vueuse/core'
import { BrushCleaningIcon, LogOutIcon, MoonIcon, SettingsIcon, SunIcon } from '@lucide/vue'
import { computed, onMounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import TasksMenu from '@/components/tasks/TasksMenu.vue'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { loadUpdateState, signedIn, updateAvailable } from '@/composables/useSession'
import { sectionOf, sections } from '@/lib/sections'
import { post } from '@/lib/api'

const route = useRoute()
const router = useRouter()
const mode = useColorMode()

const section = computed(() => sectionOf(route.path))
const goTo = (path: string | number) => {
  if (path !== route.path) void router.push(String(path))
}
const openSection = (id: string | number) => {
  const target = sections.find((s) => s.id === id)
  if (target && target.id !== section.value?.id) void router.push(target.tabs[0]!.to)
}

async function signOut() {
  await post('/logout').catch(() => null)
  signedIn.value = false
  await router.push('/login')
}

onMounted(loadUpdateState)
</script>

<template>
  <div class="flex min-h-svh flex-col">
    <header class="bg-background/95 supports-[backdrop-filter]:bg-background/80 sticky top-0 z-20 border-b backdrop-blur">
      <div class="mx-auto flex h-14 w-full max-w-6xl items-center gap-3 px-4 md:px-6">
        <RouterLink to="/" class="flex shrink-0 items-center gap-2">
          <div class="bg-primary text-primary-foreground flex size-8 items-center justify-center rounded-lg">
            <BrushCleaningIcon class="size-4" />
          </div>
          <span class="hidden font-semibold sm:inline">Balai</span>
        </RouterLink>

        <Tabs :model-value="section?.id ?? ''" class="min-w-0" @update:model-value="openSection">
          <TabsList class="max-w-full overflow-x-auto">
            <TabsTrigger v-for="item in sections" :key="item.id" :value="item.id" class="px-3">
              <component :is="item.icon" />
              <span class="hidden sm:inline">{{ item.label }}</span>
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div class="flex-1" />

        <TasksMenu />
        <Button
          variant="ghost"
          size="icon"
          :aria-label="mode === 'dark' ? 'Use light theme' : 'Use dark theme'"
          @click="mode = mode === 'dark' ? 'light' : 'dark'"
        >
          <SunIcon v-if="mode === 'dark'" />
          <MoonIcon v-else />
        </Button>
        <Tooltip>
          <TooltipTrigger as-child>
            <Button :variant="route.path === '/settings' ? 'secondary' : 'ghost'" size="icon" class="relative" as-child>
              <RouterLink to="/settings" aria-label="Settings">
                <SettingsIcon />
                <Badge v-if="updateAvailable" class="absolute -top-1 -right-1 h-4 min-w-4 px-1 text-[10px]">1</Badge>
              </RouterLink>
            </Button>
          </TooltipTrigger>
          <TooltipContent>{{ updateAvailable ? 'Settings · update available' : 'Settings' }}</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger as-child>
            <Button variant="ghost" size="icon" aria-label="Sign out" @click="signOut">
              <LogOutIcon />
            </Button>
          </TooltipTrigger>
          <TooltipContent>Sign out</TooltipContent>
        </Tooltip>
      </div>
    </header>

    <main class="mx-auto flex w-full max-w-6xl flex-1 flex-col gap-4 p-4 md:p-6">
      <Tabs v-if="section && section.tabs.length > 1" :model-value="route.path" @update:model-value="goTo">
        <TabsList variant="line">
          <TabsTrigger v-for="tab in section.tabs" :key="tab.to" :value="tab.to" class="flex-none px-3">
            {{ tab.label }}
          </TabsTrigger>
        </TabsList>
      </Tabs>
      <RouterView />
    </main>
  </div>
</template>

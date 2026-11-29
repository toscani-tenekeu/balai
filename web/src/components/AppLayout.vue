<script setup lang="ts">
import { useColorMode } from '@vueuse/core'
import { BrushCleaningIcon, LogOutIcon, MoonIcon, SettingsIcon, SunIcon } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import TasksMenu from '@/components/tasks/TasksMenu.vue'
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Button } from '@/components/ui/button'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { loadUpdateState, signedIn, updateAvailable } from '@/composables/useSession'
import { sectionOf, sections } from '@/lib/sections'
import { post } from '@/lib/api'

const route = useRoute()
const router = useRouter()
const mode = useColorMode()
const confirmingSignOut = ref(false)

const section = computed(() => sectionOf(route.path))
const goTo = (path: string | number) => {
  if (path !== route.path) void router.push(String(path))
}
const openSection = (id: string | number) => {
  if (id === 'settings') {
    if (route.path !== '/settings') void router.push('/settings')
    return
  }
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
    <header class="bg-background sticky top-0 z-20 border-b">
      <div class="mx-auto grid h-14 w-full max-w-6xl grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-2 px-4 md:grid-cols-[1fr_auto_1fr] md:px-6">
        <RouterLink to="/" class="flex items-center gap-2.5 justify-self-start">
          <div class="bg-primary text-primary-foreground flex size-8 items-center justify-center rounded-lg">
            <BrushCleaningIcon class="size-4" />
          </div>
          <div class="hidden leading-tight sm:grid">
            <span class="text-sm font-semibold">Balai</span>
            <span class="text-muted-foreground text-xs">Server care</span>
          </div>
        </RouterLink>

        <Tabs
          class="h-full min-w-0 justify-self-center overflow-x-auto"
          :model-value="route.path === '/settings' ? 'settings' : (section?.id ?? '')"
          @update:model-value="openSection"
        >
          <TabsList variant="line" class="h-full! w-max justify-center gap-4 p-0 sm:gap-6">
            <TabsTrigger
              v-for="item in sections"
              :key="item.id"
              :value="item.id"
              class="h-full flex-none px-0 after:bottom-0!"
            >
              <component :is="item.icon" />
              {{ item.label }}
            </TabsTrigger>
            <TabsTrigger value="settings" class="h-full flex-none px-0 after:bottom-0!">
              <SettingsIcon />
              Settings
              <span v-if="updateAvailable" class="bg-primary size-1.5 rounded-full" aria-label="Update available" />
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div class="flex items-center gap-1 justify-self-end">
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
              <Button variant="ghost" size="icon" aria-label="Sign out" @click="confirmingSignOut = true">
                <LogOutIcon />
              </Button>
            </TooltipTrigger>
            <TooltipContent>Sign out</TooltipContent>
          </Tooltip>
        </div>
      </div>
    </header>

    <AlertDialog v-model:open="confirmingSignOut">
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Sign out?</AlertDialogTitle>
          <AlertDialogDescription>You will need the admin password to sign in again.</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction @click="signOut">Sign out</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>

    <main class="mx-auto flex w-full max-w-6xl flex-1 flex-col gap-4 p-4 md:p-6">
      <Tabs v-if="section && section.tabs.length > 1" :model-value="route.path" @update:model-value="goTo">
        <TabsList>
          <TabsTrigger v-for="tab in section.tabs" :key="tab.to" :value="tab.to" class="px-4">
            {{ tab.label }}
          </TabsTrigger>
        </TabsList>
      </Tabs>
      <RouterView />
    </main>
  </div>
</template>

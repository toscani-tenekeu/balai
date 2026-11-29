import { HardDriveIcon, LayoutDashboardIcon, PackageIcon } from '@lucide/vue'
import type { Component } from 'vue'

export interface Tab { to: string; label: string }
export interface Section { id: string; label: string; icon: Component; tabs: Tab[] }

/** The top bar holds these sections; a section with more than one page shows them as tabs. */
export const sections: Section[] = [
  { id: 'overview', label: 'Overview', icon: LayoutDashboardIcon, tabs: [{ to: '/', label: 'Overview' }] },
  { id: 'packages', label: 'Packages', icon: PackageIcon, tabs: [{ to: '/packages', label: 'Packages' }] },
  {
    id: 'storage', label: 'Storage', icon: HardDriveIcon,
    tabs: [
      { to: '/files', label: 'Files' },
      { to: '/cleanup', label: 'Cleanup' },
    ],
  },
]

export const sectionOf = (path: string) => sections.find((s) => s.tabs.some((t) => t.to === path))

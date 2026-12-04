import { Activity, BarChart3, Boxes, Globe, Home, Layers, LayoutDashboard, Network, Settings } from 'lucide-react';
import type { LucideIcon } from 'lucide-react';
import type { ScreenId } from '@/store/uiStore';

export interface NavItem {
  id: ScreenId;
  icon: LucideIcon;
  /** Mod+N shortcut digit. */
  key: string;
}

export const NAV: NavItem[] = [
  { id: 'home', icon: Home, key: '1' },
  { id: 'system', icon: Network, key: '2' },
  { id: 'overview', icon: LayoutDashboard, key: '3' },
  { id: 'proxies', icon: Layers, key: '4' },
  { id: 'groups', icon: Boxes, key: '5' },
  { id: 'locations', icon: Globe, key: '6' },
  { id: 'stats', icon: BarChart3, key: '7' },
  { id: 'activity', icon: Activity, key: '8' },
  { id: 'settings', icon: Settings, key: '9' },
];

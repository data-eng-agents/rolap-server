const fs = require('fs');
const path = require('path');

const files = {
  'src/components/ui/button.vue': `<script setup lang="ts">
import { tv, type VariantProps } from 'tailwind-variants'
import { cn } from '@/lib/utils'

const buttonVariants = tv({
  base: 'inline-flex items-center justify-center whitespace-nowrap rounded-md text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 active:scale-[0.98]',
  variants: {
    variant: {
      default: 'bg-primary text-primary-foreground hover:bg-primary/90',
      destructive: 'bg-destructive text-destructive-foreground hover:bg-destructive/90',
      outline: 'border border-input bg-background hover:bg-accent hover:text-accent-foreground',
      secondary: 'bg-secondary text-secondary-foreground hover:bg-secondary/80',
      ghost: 'hover:bg-accent hover:text-accent-foreground',
      link: 'text-primary underline-offset-4 hover:underline',
    },
    size: {
      default: 'h-10 px-4 py-2',
      sm: 'h-9 rounded-md px-3',
      lg: 'h-11 rounded-md px-8',
      xl: 'h-12 rounded-md px-10',
      icon: 'h-10 w-10',
    },
  },
  defaultVariants: { variant: 'default', size: 'default' },
})

type ButtonVariants = VariantProps<typeof buttonVariants>

interface ButtonProps extends /* @vue-ignore */ ButtonVariants {
  asChild?: boolean
  class?: string
  disabled?: boolean
}

const props = defineProps<ButtonProps>()
</script>

<template>
  <button
    :class="cn(buttonVariants({ variant: props.variant, size: props.size }), props.class)"
    :disabled="props.disabled"
    v-bind="$attrs"
  >
    <slot />
  </button>
</template>`,

  'src/components/ui/card.vue': `<script setup lang="ts"></script>
<template>
  <div class="rounded-lg border bg-card text-card-foreground shadow-sm" v-bind="$attrs">
    <slot />
  </div>
</template>`,

  'src/components/ui/badge.vue': `<script setup lang="ts">
import { tv, type VariantProps } from 'tailwind-variants'
import { cn } from '@/lib/utils'

const badgeVariants = tv({
  base: 'inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-semibold transition-colors focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2',
  variants: {
    variant: {
      default: 'border-transparent bg-primary text-primary-foreground hover:bg-primary/80',
      secondary: 'border-transparent bg-secondary text-secondary-foreground hover:bg-secondary/80',
      destructive: 'border-transparent bg-destructive text-destructive-foreground hover:bg-destructive/80',
      outline: 'text-foreground',
    },
  },
  defaultVariants: { variant: 'default' },
})

type BadgeVariants = VariantProps<typeof badgeVariants>

interface BadgeProps extends /* @vue-ignore */ BadgeVariants {
  class?: string
}

const props = defineProps<BadgeProps>()
</script>

<template>
  <span :class="cn(badgeVariants(props), props.class)" v-bind="$attrs">
    <slot />
  </span>
</template>`,

  'src/components/ui/input.vue': `<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>
<template>
  <input type="text" class="flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm ring-offset-background file:border-0 file:bg-transparent file:text-sm file:font-medium placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50" v-bind="$attrs" :class="cn($attrs.class)" />
</template>`,

  'src/components/ui/label.vue': `<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>
<template>
  <label class="text-sm font-medium leading-none peer-disabled:cursor-not-allowed peer-disabled:opacity-70" v-bind="$attrs" :class="cn($attrs.class)">
    <slot />
  </label>
</template>`,

  'src/components/ui/separator.vue': `<script setup lang="ts">
import { cn } from '@/lib/utils'
</script>
<template>
  <hr class="shrink-0 bg-border" v-bind="$attrs" :class="cn($attrs.class)" />
</template>`,

  'src/components/ui/scroll-area.vue': `<script setup lang="ts">
import { ScrollArea, ScrollBar } from 'reka-ui'
</script>
<template>
  <ScrollArea class="relative h-full w-full rounded-[inherit]" v-bind="$attrs" :class="$attrs.class">
    <slot />
    <ScrollBar orientation="vertical" class="flex w-2.5 flex-col items-center rounded-full bg-transparent p-1 transition-colors hover:bg-muted" />
    <ScrollBar orientation="horizontal" class="flex h-2.5 flex-row items-center rounded-full bg-transparent p-1 transition-colors hover:bg-muted" />
  </ScrollArea>
</template>`,

  'src/components/ui/select.vue': `<script setup lang="ts">
import { ChevronDown, ChevronUp, Check } from '@lucide/vue'
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem, SelectGroup, SelectLabel, SelectSeparator, SelectScrollUpButton, SelectScrollDownButton } from 'reka-ui'

interface SelectProps {
  value?: string
  placeholder?: string
  options?: Array<{ value: string; label: string; disabled?: boolean }>
  'onUpdate:value'?: (value: string) => void
}
const props = defineProps<SelectProps>()
const emit = defineEmits<{ 'update:value': [value: string] }>()
</script>

<template>
  <Select :modelValue="props.value" @update:modelValue="emit('update:value', $event)">
    <SelectTrigger class="w-[180px]">
      <SelectValue :placeholder="props.placeholder" />
      <SelectTrigger :icons="[h(ChevronDown), h(ChevronUp)]" />
    </SelectTrigger>
    <SelectContent :position="['bottom', 'left']">
      <SelectScrollUpButton><ChevronUp class="h-4 w-4" /></SelectScrollUpButton>
      <SelectGroup v-for="opt in props.options" :key="opt.value">
        <SelectLabel>{{ opt.label }}</SelectLabel>
        <SelectItem :value="opt.value" :disabled="opt.disabled">
          <Check class="h-4 w-4" /><span>{{ opt.label }}</span>
        </SelectItem>
      </SelectGroup>
      <SelectSeparator />
      <SelectScrollDownButton><ChevronDown class="h-4 w-4" /></SelectScrollDownButton>
    </SelectContent>
  </Select>
</template>`,

  'src/components/ui/tabs.vue': `<script setup lang="ts">
import { Tabs, TabsList, TabsTrigger, TabsContent } from 'reka-ui'
interface TabsProps { value?: string; defaultValue?: string; 'onUpdate:value'?: (v: string) => void }
const props = defineProps<TabsProps>()
const emit = defineEmits<{ 'update:value': [value: string] }>()
</script>
<template>
  <Tabs :modelValue="props.value" @update:modelValue="emit('update:value', $event)" :defaultValue="props.defaultValue">
    <TabsList class="inline-flex h-10 items-center justify-center rounded-md bg-muted p-1 text-muted-foreground"><slot name="list" /></TabsList>
    <div><slot name="content" /></div>
  </Tabs>
</template>`,

  'src/components/ui/tabs-list.vue': `<script setup lang="ts">import { TabsList } from 'reka-ui'</script>
<template><TabsList class="inline-flex h-10 items-center justify-center rounded-md bg-muted p-1 text-muted-foreground" v-bind="$attrs" :class="$attrs.class"><slot /></TabsList></template>`,

  'src/components/ui/tabs-trigger.vue': `<script setup lang="ts">import { TabsTrigger } from 'reka-ui'</script>
<template><TabsTrigger class="inline-flex items-center justify-center whitespace-nowrap rounded-sm px-3 py-1.5 text-sm font-medium transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow-sm" v-bind="$attrs" :class="$attrs.class"><slot /></TabsTrigger></template>`,

  'src/components/ui/tabs-content.vue': `<script setup lang="ts">import { TabsContent } from 'reka-ui'</script>
<template><TabsContent class="mt-2 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2" v-bind="$attrs" :class="$attrs.class"><slot /></TabsContent></template>`,

  'src/components/ui/tooltip.vue': `<script setup lang="ts">
import { Tooltip, TooltipTrigger, TooltipContent, TooltipProvider } from 'reka-ui'
interface TooltipProps { content: string; side?: 'top'|'right'|'bottom'|'left'; align?: 'start'|'center'|'end'; sideOffset?: number }
const props = defineProps<TooltipProps>()
</script>
<template>
  <TooltipProvider><Tooltip :side="props.side || 'top'" :align="props.align || 'center'" :sideOffset="props.sideOffset || 4">
    <TooltipTrigger as-child><slot name="trigger" /></TooltipTrigger>
    <TooltipContent class="z-50 overflow-hidden rounded-md border bg-popover px-3 py-1.5 text-sm text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2" v-bind="$attrs" :class="$attrs.class">{{ props.content }}</TooltipContent>
  </Tooltip></TooltipProvider>
</template>`,

  'src/components/ui/dialog.vue': `<script setup lang="ts">
import { X } from '@lucide/vue'
import { Dialog, DialogTrigger, DialogPortal, DialogOverlay, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogClose } from 'reka-ui'
interface DialogProps { open?: boolean; 'onUpdate:open'?: (open: boolean) => void }
const props = defineProps<DialogProps>()
const emit = defineEmits<{ 'update:open': [open: boolean] }>
</script>
<template>
  <Dialog :modelValue="props.open" @update:modelValue="emit('update:open', $event)">
    <DialogPortal>
      <DialogOverlay class="fixed inset-0 z-50 bg-black/80 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0" />
      <DialogContent class="fixed left-[50%] top-[50%] z-50 grid w-full max-w-lg translate-x-[-50%] translate-y-[-50%] gap-4 border bg-background p-6 shadow-lg duration-200 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 data-[state=closed]:slide-out-to-left-1/2 data-[state=closed]:slide-out-to-top-[48%] data-[state=open]:slide-in-from-left-1/2 data-[state=open]:slide-in-from-top-[48%] sm:rounded-lg">
        <DialogHeader><DialogTitle class="text-lg font-semibold leading-none tracking-tight"><slot name="title" /></DialogTitle><DialogDescription class="text-sm text-muted-foreground"><slot name="description" /></DialogDescription></DialogHeader>
        <slot /><DialogClose as-child><button class="absolute right-4 top-4 rounded-sm opacity-70 ring-offset-background transition-opacity hover:opacity-100 focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2 disabled:pointer-events-none data-[state=open]:bg-accent data-[state=open]:text-accent-foreground"><X class="h-4 w-4" /><span class="sr-only">Close</span></button></DialogClose>
      </DialogContent>
    </DialogPortal>
    <slot name="trigger" />
  </Dialog>
</template>`,

  'src/components/ui/dropdown-menu.vue': `<script setup lang="ts">
import { Check, ChevronRight } from '@lucide/vue'
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuShortcut, DropdownMenuGroup, DropdownMenuPortal, DropdownMenuSub, DropdownMenuSubTrigger, DropdownMenuSubContent } from 'reka-ui'
interface DropdownMenuProps { items?: Array<{ label: string; value?: string; icon?: any; shortcut?: string; disabled?: boolean; items?: any[] }> }
const props = defineProps<DropdownMenuProps>()
</script>
<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child><slot name="trigger" /></DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent class="z-50 min-w-[8rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2">
        <slot />
        <template v-if="props.items">
          <DropdownMenuGroup v-for="item in props.items" :key="item.label">
            <DropdownMenuItem v-if="!item.items" :disabled="item.disabled" :inset="item.icon"><template #default="{ active, checked }"><span class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50" :class="{ 'bg-accent text-accent-foreground': active }"><template v-if="item.icon"><component :is="item.icon" class="mr-2 h-4 w-4" /></template><span>{{ item.label }}</span><template v-if="item.shortcut"><DropdownMenuShortcut>{{ item.shortcut }}</DropdownMenuShortcut></template><Check class="ml-auto h-4 w-4" v-if="checked" /></span></template></DropdownMenuItem>
            <DropdownMenuSub v-else><DropdownMenuSubTrigger :inset="item.icon"><template #default="{ open }"><span class="flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[state=open]:bg-accent data-[state=open]:text-accent-foreground" :class="{ 'bg-accent text-accent-foreground': open }"><template v-if="item.icon"><component :is="item.icon" class="mr-2 h-4 w-4" /></template>{{ item.label }}<ChevronRight class="ml-auto h-4 w-4" /></span></template></DropdownMenuSubTrigger><DropdownMenuSubContent><DropdownMenuGroup v-for="sub in item.items" :key="sub.label"><DropdownMenuItem :disabled="sub.disabled" :inset="sub.icon"><template #default="{ active, checked }"><span class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none transition-colors focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50" :class="{ 'bg-accent text-accent-foreground': active }"><template v-if="sub.icon"><component :is="sub.icon" class="mr-2 h-4 w-4" /></template><span>{{ sub.label }}</span><Check class="ml-auto h-4 w-4" v-if="checked" /></span></template></DropdownMenuItem></DropdownMenuGroup></DropdownMenuSubContent></DropdownMenuSub>
          </DropdownMenuGroup>
        </template>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenu>
</template>`,

  'src/components/ui/sonner.vue': `<script setup lang="ts">import { Toaster } from 'vue-sonner'
interface SonnerProps { position?: 'top-left'|'top-right'|'bottom-left'|'bottom-right'|'top-center'|'bottom-center'; theme?: 'light'|'dark'|'system'; toastOptions?: Record<string, unknown> }
const props = defineProps<SonnerProps>()
</script><template><Toaster :position="props.position || 'top-right'" :theme="props.theme || 'system'" :toastOptions="props.toastOptions || {}" /></template>`,

  'src/components/ui/skeleton.vue': `<script setup lang="ts">import { cn } from '@/lib/utils'</script><template><div class="animate-pulse rounded-md bg-muted" v-bind="$attrs" :class="cn($attrs.class)" /></template>`,

  'src/components/ui/sidebar.vue': `<script setup lang="ts">
import { ChevronLeft, ChevronRight, LayoutDashboard, Database, FileText, Terminal, Server, Settings } from '@lucide/vue'
import { ref } from 'vue'
import { useRoute } from 'vue-router'
import type {} from 'vue'
const route = useRoute()
const collapsed = ref(false)
const navItems = [{ label: 'Dashboard', icon: LayoutDashboard, path: '/', badge: null },{ label: 'Connections', icon: Database, path: '/connections', badge: null },{ label: 'Schema', icon: FileText, path: '/schema', badge: null },{ label: 'Query', icon: Terminal, path: '/query', badge: null },{ label: 'XMLA', icon: Server, path: '/xmla', badge: null },{ label: 'Settings', icon: Settings, path: '/settings', badge: null }]
const isActive = (path: string) => route.path.startsWith(path) && path !== '/'
</script>
<template>
  <aside class="fixed left-0 top-0 z-40 h-screen border-r bg-sidebar transition-all duration-300" :class="{ 'w-64': !collapsed, 'w-16': collapsed }">
    <div class="flex h-full flex-col"><div class="flex h-16 items-center justify-between border-b px-4" v-if="!collapsed"><h1 class="text-lg font-semibold">OlapAssist</h1><button @click="collapsed = true" class="p-1 rounded hover:bg-accent" aria-label="Collapse sidebar"><ChevronLeft class="h-4 w-4" /></button></div><div v-else class="flex h-16 items-center justify-center border-b"><button @click="collapsed = false" class="p-1 rounded hover:bg-accent" aria-label="Expand sidebar"><ChevronRight class="h-4 w-4" /></button></div>
    <nav class="flex-1 overflow-y-auto p-2 space-y-1"><template v-for="item in navItems" :key="item.path"><router-link :to="item.path" class="flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground" :class="{ 'bg-accent text-accent-foreground': isActive(item.path), 'text-sidebar-foreground': !isActive(item.path), 'justify-center px-2': collapsed }" :title="collapsed ? item.label : ''"><component :is="item.icon" class="h-4 w-4 flex-shrink-0" /><span v-if="!collapsed">{{ item.label }}</span><span v-if="!collapsed && item.badge" class="ml-auto"><span class="badge">{{ item.badge }}</span></span></router-link></template></nav>
    <div class="border-t p-4" v-if="!collapsed"><div class="text-xs text-muted-foreground">OlapAssist v0.1.0</div></div></div>
  </aside>
</template>`
};

for (const [filePath, content] of Object.entries(files)) {
  const fullPath = path.join(process.cwd(), filePath);
  fs.writeFileSync(fullPath, content, 'utf8');
  console.log('Written: ' + filePath);
}
console.log('All UI components written');
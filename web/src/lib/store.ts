import { create } from 'zustand'
import { createJSONStorage, persist } from 'zustand/middleware'
import type { Language } from '@/lib/i18n'
import { clearPersistedQueryCache } from '@/lib/query'

type Store = {
    url: string
    user: string
    pass: string
    bannerDismissed: boolean
    language: Language | undefined
    checkRemoteUsage: boolean
    hasHydrated: boolean
}

type PersistedStore = Pick<
    Store,
    'url' | 'user' | 'pass' | 'bannerDismissed' | 'language' | 'checkRemoteUsage'
>

export const useStore = create<Store>()(
    persist(
        (): Store => ({
            url: '',
            user: '',
            pass: '',
            bannerDismissed: false,
            language: undefined,
            checkRemoteUsage: true,
            hasHydrated: false,
        }),
        {
            name: 'strata-auth-store',
            storage: createJSONStorage<PersistedStore>(() => localStorage),
            partialize: ({
                url,
                user,
                pass,
                bannerDismissed,
                language,
                checkRemoteUsage,
            }): PersistedStore => ({
                url,
                user,
                pass,
                bannerDismissed,
                language,
                checkRemoteUsage,
            }),
        }
    )
)

if (useStore.persist.hasHydrated()) {
    useStore.setState({ hasHydrated: true })
}
useStore.persist.onFinishHydration(() => {
    useStore.setState({ hasHydrated: true })
})

export function clearAuthSession() {
    useStore.setState({ user: '', pass: '' })
    clearPersistedQueryCache()
}

/**
 * RC API address when Strata is served behind Orbit (`/tools/strata/`): the page directory on the same
 * origin. Orbit injects the rclone credentials, so the browser never holds them. Empty in dev, where
 * the login page talks to the local `rclone rcd` started by vite.config.ts.
 */
export function orbitRcUrl(): string {
    if (import.meta.env.DEV) return ''
    return new URL('.', window.location.href).href
}

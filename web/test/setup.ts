import { enableAutoUnmount } from '@vue/test-utils'
import { afterEach } from 'vitest'

/*
 * **Every page a test mounts is unmounted when that test ends** (DEV-1689). `mountSuspended`
 * leaves it mounted, and every page in a file shares one router and one set of reads. So each
 * page an earlier test left behind still redrew on every change of address: late in
 * `screens.nuxt.spec.ts` a navigation took 2 to 4 seconds rather than 0.1, and ran out of
 * time on a slow CI machine. A page left behind also hears the next test's keys, since `J`
 * and `K` listen on `window`.
 */
enableAutoUnmount(afterEach)

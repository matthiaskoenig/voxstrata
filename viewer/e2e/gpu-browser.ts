// The browsers of the local timing gates (the project `perf`): Chromium on the machine's GPU
// (WebGPU on Vulkan) where it finds one, else on SwiftShader, the CPU implementation of Vulkan the
// e2e project draws with (playwright.config.ts); `VOXSTRATA_PERF_BACKEND=swiftshader` takes
// SwiftShader anyway. The gates hold on a GPU only: on SwiftShader their numbers are printed.
import { chromium, test, type Browser } from '@playwright/test'
import { quietMachine, QUIET_WAIT_MS } from './machine'

/** Chromium on the machine's GPU. */
export const HARDWARE = [
  '--enable-unsafe-webgpu',
  '--enable-features=Vulkan',
  '--use-angle=vulkan',
  '--ignore-gpu-blocklist',
]

/** Chromium on SwiftShader, as the e2e project. */
export const SWIFTSHADER = [
  '--enable-unsafe-webgpu',
  '--use-webgpu-adapter=swiftshader',
  '--use-angle=swiftshader',
  '--enable-features=Vulkan',
  '--use-vulkan=swiftshader',
]

/**
 * The adapter of a browser's WebGPU on the page at `url` (of the site under test, which a page of
 * another origin's isolation would not change): `vendor architecture`, with `(fallback)` when it
 * is one; undefined without WebGPU (Firefox on Linux).
 */
export async function adapterOf(browser: Browser, url: string): Promise<string | undefined> {
  const page = await browser.newPage()
  await page.goto(url)
  const info = await page.evaluate(async () => {
    if (!('gpu' in navigator)) return undefined
    const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' })
    if (!adapter) return undefined
    const { vendor, architecture } = adapter.info
    return { vendor, architecture, fallback: adapter.info.isFallbackAdapter }
  })
  await page.close()
  if (!info) return undefined
  return `${info.vendor} ${info.architecture}${info.fallback ? ' (fallback)' : ''}`
}

/**
 * Chromium on the machine's GPU where it finds one, else on SwiftShader (and always with
 * `VOXSTRATA_PERF_BACKEND=swiftshader`), its adapter asked for on the page at `url`: the browser,
 * its adapter and whether that is the GPU. On the GPU it waits for a quiet machine first (machine.ts:
 * the card it draws on and the load, `QUIET_WAIT_MS` at most, the test's time grown by it), and
 * skips the test where the machine stays busy, saying so, rather than gating on a shared card.
 */
export async function launchChromium(url: string): Promise<{
  browser: Browser
  adapter: string | undefined
  hardware: boolean
}> {
  const forced = process.env.VOXSTRATA_PERF_BACKEND === 'swiftshader'
  let browser = await chromium.launch({ args: forced ? SWIFTSHADER : HARDWARE })
  let adapter = await adapterOf(browser, url)
  const hardware = !forced && adapter !== undefined && !/swiftshader|fallback/.test(adapter)
  if (!forced && !hardware) {
    await browser.close()
    browser = await chromium.launch({ args: SWIFTSHADER })
    adapter = await adapterOf(browser, url)
  }
  if (hardware) {
    test.setTimeout(test.info().timeout + QUIET_WAIT_MS)
    const machine = await quietMachine()
    const waited = machine.waitedMs > 0 ? ` after ${(machine.waitedMs / 1000).toFixed(0)} s` : ''
    console.log(`machine: ${machine.text}${waited}`)
    if (!machine.quiet) {
      await browser.close()
      test.skip(true, `machine busy: ${machine.busy ?? machine.text}`)
    }
  }
  return { browser, adapter, hardware }
}

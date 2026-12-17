// A local S3-compatible endpoint (s3rver, in this process) for the test of a store on object
// storage (e2e/object-storage.spec.ts): a bucket with the CORS rule of docs/viewer.md, the golden
// stores `voxel-lobule` and `fem-2d-lobule` uploaded into it, read anonymously as a bucket with a
// public-read policy is. It listens on a free port of 127.0.0.1 and keeps its objects in a
// directory under the temporary directory (TMPDIR), removed by `close`. `node scripts/s3-local.ts` starts
// it, prints the URLs of the two stores and runs until stopped.
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, relative, sep } from 'node:path'
import { pathToFileURL } from 'node:url'
import S3rver from 's3rver'
import { goldenDir, type GoldenCase } from '../test/golden'

/** The CORS rule a bucket needs (S3's JSON): the same JSON is in docs/viewer.md, a test compares. */
export const CORS_RULE = {
  CORSRules: [
    {
      AllowedOrigins: ['*'],
      AllowedMethods: ['GET', 'HEAD'],
      AllowedHeaders: ['Range'],
      ExposeHeaders: ['Content-Range', 'Content-Length', 'Content-Encoding', 'ETag'],
      MaxAgeSeconds: 3600,
    },
  ],
}

/** The stores uploaded, each as `<case>/result.zarr` in the bucket. */
export const STORES: GoldenCase[] = ['voxel-lobule', 'fem-2d-lobule']

export const BUCKET = 'voxstrata-results'

/** The rule as the XML of a bucket's CORS configuration, which s3rver takes. */
export function corsXml(rule: typeof CORS_RULE = CORS_RULE): string {
  const tags = (name: string, values: string[]): string =>
    values.map((value) => `<${name}>${value}</${name}>`).join('')
  const rules = rule.CORSRules.map(
    (r) =>
      '<CORSRule>' +
      tags('AllowedOrigin', r.AllowedOrigins) +
      tags('AllowedMethod', r.AllowedMethods) +
      tags('AllowedHeader', r.AllowedHeaders) +
      tags('ExposeHeader', r.ExposeHeaders) +
      `<MaxAgeSeconds>${String(r.MaxAgeSeconds)}</MaxAgeSeconds></CORSRule>`,
  )
  return `<CORSConfiguration>${rules.join('')}</CORSConfiguration>`
}

export interface S3Local {
  /** The URL of the bucket, without a trailing slash. */
  url: string
  /** The URL of the store of golden case `name`. */
  store(name: GoldenCase): string
  close(): Promise<void>
}

async function files(dir: string): Promise<string[]> {
  const found: string[] = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) found.push(...(await files(path)))
    else found.push(path)
  }
  return found
}

/** Starts the endpoint and uploads the stores. */
export async function startS3Local(): Promise<S3Local> {
  const root = await mkdtemp(join(tmpdir(), 'voxstrata-viewer-s3-'))
  const server = new S3rver({
    address: '127.0.0.1',
    port: 0,
    silent: true,
    directory: join(root, 'data'),
    configureBuckets: [{ name: BUCKET, configs: [Buffer.from(corsXml())] }],
  })
  try {
    const { port } = await server.run()
    const url = `http://127.0.0.1:${String(port)}/${BUCKET}`
    for (const name of STORES) {
      const dir = join(goldenDir(name), 'result.zarr')
      const all = await files(dir)
      for (let i = 0; i < all.length; i += 16) {
        await Promise.all(
          all.slice(i, i + 16).map(async (path) => {
            const key = `${name}/result.zarr/${relative(dir, path).split(sep).join('/')}`
            const response = await fetch(`${url}/${key}`, {
              method: 'PUT',
              body: await readFile(path),
            })
            if (!response.ok)
              throw new Error(`the upload of ${key} failed: ${String(response.status)}`)
          }),
        )
      }
    }
    return {
      url,
      store: (name) => `${url}/${name}/result.zarr`,
      close: async () => {
        await server.close()
        await rm(root, { recursive: true, force: true })
      },
    }
  } catch (error) {
    await server.close().catch(() => undefined)
    await rm(root, { recursive: true, force: true })
    throw error
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const s3 = await startS3Local()
  for (const name of STORES) console.log(`${name}: ${s3.store(name)}`)
  const stop = (): void => void s3.close().then(() => process.exit(0))
  process.on('SIGINT', stop)
  process.on('SIGTERM', stop)
}

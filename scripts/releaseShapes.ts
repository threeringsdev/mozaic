import { spawnSync } from "node:child_process"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import path from "node:path"
import { compareVersions, parseVersion } from "../app/src/main/version.ts"

type Versions = ReadonlyMap<string, string>
type Ran = { readonly status: number | null; readonly stdout: string; readonly stderr: string }

const REPOSITORY = path.join(import.meta.dirname, "..")
const WIT = /^extensions\/([^/]+)\/wit\/[^/]+\.wit$/
const PACKAGE = /^package ([^@\s]+)@([^;\s]+);/m
const STOPS = /\((?:bump|bump-uncompared)\)$/
const ONLY_FINDINGS = 1

export const lastStable = (tags: readonly string[]) =>
  tags
    .flatMap((tag) => {
      const version = tag.startsWith("v") ? parseVersion(tag.slice(1)) : null
      return version && version.prerelease.length === 0 && !version.build ? [{ tag, version }] : []
    })
    .sort((one, other) => compareVersions(other.version, one.version))[0]?.tag

export const problemsOf = (extension: string, { status, stdout, stderr }: Ran) => {
  if (status !== 0 && status !== ONLY_FINDINGS) return [`${extension} couldn't be checked: ${stderr.trim()}`]
  return stdout.split("\n").filter((line) => STOPS.test(line))
}

export const changesBetween = (before: Versions, now: Versions) => [
  ...[...now].flatMap(([name, version]) => {
    const old = before.get(name)
    if (old === version) return []
    return [old ? `\`${name}\` ${old} → ${version}` : `\`${name}\` ${version} is new`]
  }),
  ...[...before.keys()].filter((name) => !now.has(name)).map((name) => `\`${name}\` is gone`),
]

const execute = (program: string, args: readonly string[], env = process.env): Ran => {
  const { error, status, stdout, stderr } = spawnSync(program, args, { encoding: "utf8", env })
  if (error) throw error
  return { status, stdout, stderr }
}

const git = (...args: readonly string[]) => {
  const { status, stdout, stderr } = execute("git", ["-C", REPOSITORY, ...args])
  if (status !== 0) throw new Error(stderr.trim())
  return stdout
}

const linesOf = (text: string) => text.split("\n").filter(Boolean)

const lastStableHere = () =>
  lastStable(linesOf(git("tag", "--list", "v*", "--merged", "HEAD", "--no-contains", "HEAD")))

const witsAt = (commit: string) =>
  linesOf(git("ls-tree", "-r", "--name-only", commit, "extensions")).filter((file) => WIT.test(file))

const versionsAt = (commit: string): Versions =>
  new Map(
    witsAt(commit).flatMap((file) => {
      const [, name, version] = PACKAGE.exec(git("show", `${commit}:${file}`)) ?? []
      return name && version ? [[name, version] as const] : []
    }),
  )

export const changesSinceStable = () => {
  const since = lastStableHere()
  return since ? { since, changes: changesBetween(versionsAt(since), versionsAt("HEAD")) } : undefined
}

const lintedSince = (mozaic: string, config: string, since: string) => (extension: string) =>
  problemsOf(
    extension,
    execute(mozaic, ["lint", path.join(REPOSITORY, "extensions", extension), "--since", since], {
      ...process.env,
      MOZAIC_SDK: REPOSITORY,
      MOZAIC_WIT: path.join(REPOSITORY, "wit"),
      MOZAIC_CONFIG_DIR: config,
    }),
  )

export const checkShapes = (mozaic: string) => {
  const since = lastStableHere()
  if (!since) return "There is no stable release before this one, so there is nothing to compare with."
  const extensions = [...new Set(witsAt("HEAD").map((file) => WIT.exec(file)?.[1] ?? ""))]
  const config = mkdtempSync(path.join(tmpdir(), "mozaic-shapes-"))
  try {
    const problems = extensions.flatMap(lintedSince(path.resolve(mozaic), config, since))
    if (problems.length) throw new Error(`changed since ${since} without the version it needs:\n${problems.join("\n")}`)
    return `All ${extensions.length} extensions have the versions they need since ${since}.`
  } finally {
    rmSync(config, { recursive: true, force: true })
  }
}

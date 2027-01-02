import { spawnSync } from "node:child_process"
import { createHash } from "node:crypto"
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs"
import path from "node:path"
import { parseVersion } from "../app/src/main/version.ts"

type Identity = { readonly bundleId: string; readonly teamId: string }
type Purpose = "sign" | "try"
type Sum = { readonly name: string; readonly sha256: string }
type Zip = Sum & { readonly bytes: number }
type Changes = { readonly since: string; readonly changes: readonly string[] }
type Built = { readonly version: string; readonly commit: string; readonly minMacos: string; readonly zip: Zip }

const REPOSITORY = path.join(import.meta.dirname, "..")
const IDENTITY: Identity = JSON.parse(readFileSync(path.join(REPOSITORY, "app/packaging/release.json"), "utf8"))

export const PROGRAMS = "Contents/Resources/sdk/target/release"
export const SIGNED = ["mozaicd", "mozaic", "mozaic-pty", "mozaic-update"]
const ARCH = "arm64"

const FUSES = {
  runAsNode: false,
  enableNodeOptionsEnvironmentVariable: false,
  enableNodeCliInspectArguments: false,
  enableEmbeddedAsarIntegrityValidation: true,
  onlyLoadAppFromAsar: true,
}

const SIGNING: Record<Purpose, readonly string[]> = {
  sign: ["-c.forceCodeSigning=true", "-c.dmg.sign=true"],
  try: ["-c.mac.identity=-", "-c.mac.notarize=false"],
}

const USAGE = `usage: bun scripts/release.ts version <run number> [tag]
       bun scripts/release.ts bundle-args sign|try <run number>
       bun scripts/release.ts verify <app> <dmg>
       bun scripts/release.ts smoke <app>
       bun scripts/release.ts manifest <app> <folder>
       bun scripts/release.ts notes <version>
       bun scripts/release.ts shapes <mozaic>`

export const versionFrom = (tag: string, run: string) => {
  if (!tag) return `0.0.0-try.${run}`
  const version = tag.replace(/^v/, "")
  const parsed = parseVersion(version)
  if (version === tag || !parsed || parsed.build) throw new Error(`"${tag}" isn't a tag like v0.2.0 or v0.2.0-rc.1`)
  return version
}

export const isPrerelease = (version: string) => Boolean(parseVersion(version)?.prerelease.length)

export const bundleArguments = (purpose: Purpose, run: string) => [
  `-c.appId=${IDENTITY.bundleId}`,
  `-c.buildVersion=${run}`,
  ...Object.entries(FUSES).map(([fuse, on]) => `-c.electronFuses.${fuse}=${on}`),
  ...SIGNING[purpose],
]

export const requirement = ({ bundleId, teamId }: Identity) =>
  [
    `identifier "${bundleId}"`,
    "anchor apple generic",
    "certificate 1[field.1.2.840.113635.100.6.2.6] exists",
    "certificate leaf[field.1.2.840.113635.100.6.1.13] exists",
    `certificate leaf[subject.OU] = "${teamId}"`,
    "notarized",
  ].join(" and ")

export const signatureProblems = (program: string, said: string, team = IDENTITY.teamId) => {
  const flags = /^CodeDirectory .*\bflags=\w+\(([^)]*)\)/m.exec(said)?.[1]?.split(",") ?? []
  const signer = /^TeamIdentifier=(.*)$/m.exec(said)?.[1] ?? "not set"
  return [
    ...(flags.includes("runtime") ? [] : [`${program} isn't signed with the hardened runtime`]),
    ...(signer === team ? [] : [`${program}'s team is ${signer}, not ${team}`]),
  ]
}

export const manifest = (built: Built) => ({ format: 1, arch: ARCH, ...built })

export const checksums = (files: readonly Sum[]) => files.map(({ name, sha256 }) => `${sha256}  ${name}\n`).join("")

const HELPER = `/Applications/Mozaic.app/${PROGRAMS}/mozaic-update`

const fileName = (version: string, kind: "dmg" | "zip") => `Mozaic-${version}-${ARCH}.${kind}`

const changedVersions = (changed?: Changes) =>
  changed?.changes.length
    ? `

If you write extensions, these versions changed since ${changed.since}:

${changed.changes.map((change) => `- ${change}`).join("\n")}`
    : ""

export const notes = (version: string, changed?: Changes) =>
  `Mozaic runs on a Mac with Apple silicon. To install it, download \`${fileName(version, "dmg")}\`, open it, and drag Mozaic to your Applications folder.

Mozaic looks for a new version every 6 hours and downloads it. **App update**, at the top of the window, says when one is ready and installs it when you choose. To get release candidates too, set **Versions** to prerelease in Settings → Updates.

Each update keeps the version before it, with your data as it was then. To go back to it, open **App update**, or run this in Terminal if Mozaic doesn't open. It asks first, and what you did since the update is put aside, not deleted.

\`\`\`sh
${HELPER} go-back
\`\`\`

A version you replaced by hand isn't kept, so this can't bring it back.${changedVersions(changed)}`

const execute = (program: string, ...args: readonly string[]) => {
  const { error, status, stdout, stderr } = spawnSync(program, args, { encoding: "utf8" })
  if (error) throw error
  return { passed: status === 0, said: `${stdout}${stderr}`.trim() }
}

const answerTo = (program: string, ...args: readonly string[]) => {
  const { passed, said } = execute(program, ...args)
  if (!passed) throw new Error(said)
  return said
}

const plistValue = (app: string, key: string) =>
  answerTo("/usr/bin/plutil", "-extract", key, "raw", path.join(app, "Contents/Info.plist"))

const versionOf = (app: string) => plistValue(app, "CFBundleShortVersionString")

const IN_REPOSITORY = ["-C", REPOSITORY]

const releaseVersion = (run: string, tag: string) => {
  const version = versionFrom(tag, run)
  if (tag && !execute("git", ...IN_REPOSITORY, "merge-base", "--is-ancestor", "HEAD", "origin/main").passed)
    throw new Error(`the commit of ${tag} isn't on main`)
  return `version=${version}\nprerelease=${isPrerelease(version)}`
}

const programProblems = (app: string, program: string) => {
  const file = path.join(app, PROGRAMS, program)
  return existsSync(file)
    ? signatureProblems(program, execute("/usr/bin/codesign", "-dv", file).said)
    : [`${program} isn't in the app`]
}

const verify = (app: string, dmg: string, version: string) => {
  const checks = [
    ["/usr/bin/codesign", "--verify", "--deep", "--strict", `-R=${requirement(IDENTITY)}`, app],
    ["/usr/sbin/spctl", "--assess", "--type", "execute", app],
    ["/usr/bin/xcrun", "stapler", "validate", app],
    ["/usr/bin/xcrun", "stapler", "validate", dmg],
  ] as const
  const failed = checks
    .map(([program, ...args]) => execute(program, ...args))
    .flatMap(({ passed, said }) => (passed ? [] : [said]))
  const found = versionOf(app)
  const problems = [
    ...failed,
    ...SIGNED.flatMap((program) => programProblems(app, program)),
    ...(found === version ? [] : [`the app says ${found}, not ${version}`]),
  ]
  if (problems.length) throw new Error(problems.join("\n"))
}

const sumOf = (folder: string, name: string): Zip => {
  const content = readFileSync(path.join(folder, name))
  return { name, bytes: content.length, sha256: createHash("sha256").update(content).digest("hex") }
}

const writeManifest = (app: string, folder: string) => {
  const version = versionOf(app)
  const built = {
    version,
    commit: answerTo("git", ...IN_REPOSITORY, "rev-parse", "HEAD"),
    minMacos: plistValue(app, "LSMinimumSystemVersion"),
    zip: sumOf(folder, fileName(version, "zip")),
  }
  writeFileSync(path.join(folder, "manifest.json"), `${JSON.stringify(manifest(built), null, 2)}\n`)
  const names = readdirSync(folder).filter((name) => name !== "SHA256SUMS")
  writeFileSync(path.join(folder, "SHA256SUMS"), checksums(names.sort().map((name) => sumOf(folder, name))))
}

const main = async ([command, ...args]: readonly string[]) => {
  const [first = "", second = ""] = args
  if (command === "version" && first) console.log(releaseVersion(first, second))
  else if (command === "bundle-args" && (first === "sign" || first === "try") && second)
    console.log(bundleArguments(first, second).join("\n"))
  else if (command === "verify" && second) verify(first, second, process.env.MOZAIC_VERSION ?? "")
  else if (command === "smoke" && first) {
    const { smoke } = await import("./releaseSmoke.ts")
    await smoke(first, versionOf(first))
  } else if (command === "manifest" && second) writeManifest(first, second)
  else if (command === "notes" && first) {
    const { changesSinceStable } = await import("./releaseShapes.ts")
    console.log(notes(first, changesSinceStable()))
  } else if (command === "shapes" && first) {
    const { checkShapes } = await import("./releaseShapes.ts")
    console.log(checkShapes(first))
  } else {
    console.error(USAGE)
    process.exitCode = 2
  }
}

if (import.meta.main)
  main(process.argv.slice(2)).catch((error: unknown) => {
    console.error(`scripts/release.ts: ${error instanceof Error ? error.message : error}`)
    process.exitCode = 1
  })

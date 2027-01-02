import { readFileSync } from "node:fs"
import path from "node:path"
import { describe, expect, it } from "vitest"
import {
  bundleArguments,
  checksums,
  isPrerelease,
  manifest,
  notes,
  requirement,
  SIGNED,
  signatureProblems,
  versionFrom,
} from "../../scripts/release.ts"
import identity from "../packaging/release.json"

const repository = path.join(import.meta.dirname, "../..")
const read = (file: string) => readFileSync(path.join(repository, file), "utf8")

describe("the version of a release", () => {
  it.each([
    ["v0.2.0", "0.2.0", false],
    ["v0.2.0-rc.1", "0.2.0-rc.1", true],
  ])("comes from the tag %s", (tag, version, prerelease) => {
    expect(versionFrom(tag, "7")).toBe(version)
    expect(isPrerelease(version)).toBe(prerelease)
  })

  it("is made up from the run's number for a try", () => {
    expect(versionFrom("", "7")).toBe("0.0.0-try.7")
  })

  it.each(["0.2.0", "v0.2", "version-2", "vv0.2.0", "v0.2.0+mine"])("is refused for the tag %s", (tag) => {
    expect(() => versionFrom(tag, "7")).toThrow(`"${tag}" isn't a tag like v0.2.0 or v0.2.0-rc.1`)
  })
})

describe("what electron-builder is told", () => {
  const SAME = [
    "-c.appId=dev.threerings.mozaic",
    "-c.buildVersion=7",
    "-c.electronFuses.runAsNode=false",
    "-c.electronFuses.enableNodeOptionsEnvironmentVariable=false",
    "-c.electronFuses.enableNodeCliInspectArguments=false",
    "-c.electronFuses.enableEmbeddedAsarIntegrityValidation=true",
    "-c.electronFuses.onlyLoadAppFromAsar=true",
  ]

  it("signs the app and the DMG of a release, or fails", () => {
    expect(bundleArguments("sign", "7")).toEqual([...SAME, "-c.forceCodeSigning=true", "-c.dmg.sign=true"])
  })

  it("signs a try without a certificate and doesn't notarize it", () => {
    expect(bundleArguments("try", "7")).toEqual([...SAME, "-c.mac.identity=-", "-c.mac.notarize=false"])
  })
})

describe("what a release's signatures must be", () => {
  const signed = (flags: string, team: string) =>
    [
      "Executable=/x/Mozaic.app/Contents/Resources/sdk/target/release/mozaicd",
      "Identifier=mozaicd",
      "Format=Mach-O thin (arm64)",
      `CodeDirectory v=20500 size=43265 flags=${flags} hashes=1341+7 location=embedded`,
      "Signature size=9057",
      "Timestamp=Jan 1, 2027 at 11:10:28 AM",
      "Info.plist=not bound",
      `TeamIdentifier=${team}`,
      "Runtime Version=15.5.0",
      "Sealed Resources=none",
      "Internal requirements count=1 size=184",
    ].join("\n")

  it("is the requirement the update helper checks too", () => {
    expect(`${requirement(identity)}\n`).toBe(read("app/test/fixtures/requirement.txt"))
  })

  it("is asked of every program in the app, the update helper too", () => {
    expect(SIGNED).toEqual(["mozaicd", "mozaic", "mozaic-pty", "mozaic-update"])
  })

  it("passes a program with the hardened runtime and our team", () => {
    expect(signatureProblems("mozaicd", signed("0x10000(runtime)", "VNRB88RSAG"))).toEqual([])
  })

  it("refuses one without the hardened runtime", () => {
    expect(signatureProblems("mozaicd", signed("0x0(none)", "VNRB88RSAG"))).toEqual([
      "mozaicd isn't signed with the hardened runtime",
    ])
  })

  it("refuses one from another team", () => {
    expect(signatureProblems("mozaicd", signed("0x10000(runtime)", "24VZTF6M5V"))).toEqual([
      "mozaicd's team is 24VZTF6M5V, not VNRB88RSAG",
    ])
  })

  it("refuses one signed without a certificate, or not at all", () => {
    expect(signatureProblems("mozaicd", signed("0x10002(adhoc,runtime)", "not set"))).toEqual([
      "mozaicd's team is not set, not VNRB88RSAG",
    ])
    expect(signatureProblems("mozaicd", "mozaicd: code object is not signed at all")).toHaveLength(2)
  })
})

describe("the files beside the app", () => {
  const sha256 = "a".repeat(64)

  it("has a manifest for the updater", () => {
    const zip = { name: "Mozaic-0.2.1-arm64.zip", bytes: 3, sha256 }
    expect(manifest({ version: "0.2.1", commit: "ebc68aef", minMacos: "13.0", zip })).toEqual({
      format: 1,
      version: "0.2.1",
      commit: "ebc68aef",
      minMacos: "13.0",
      arch: "arm64",
      zip,
    })
  })

  it("has checksums that shasum can check", () => {
    expect(
      checksums([
        { name: "Mozaic-0.2.1-arm64.zip", sha256 },
        { name: "manifest.json", sha256 },
      ]),
    ).toBe(`${sha256}  Mozaic-0.2.1-arm64.zip\n${sha256}  manifest.json\n`)
  })

  it("has notes that say how to install it, and how the next one comes", () => {
    const text = notes("0.2.1")
    expect(text).toContain("`Mozaic-0.2.1-arm64.dmg`")
    expect(text).toContain("drag Mozaic to your Applications folder")
    expect(text).toContain("looks for a new version every 6 hours")
    expect(text).toContain("**App update**, at the top of the window")
    expect(text).toContain("To get release candidates too, set **Versions** to prerelease in Settings → Updates")
    expect(text).not.toContain("drag the new app over the old one")
  })

  it("has notes that say how to go back", () => {
    expect(notes("0.2.1")).toContain(
      "```sh\n/Applications/Mozaic.app/Contents/Resources/sdk/target/release/mozaic-update go-back\n```",
    )
    expect(notes("0.2.1")).toContain("put aside, not deleted")
  })

  it("has notes that end with the versions that changed, when any did", () => {
    const changes = ["`mozaic:agent` 0.13.0 → 0.14.0", "`mozaic:web` 0.2.0 is new"]
    expect(notes("0.3.0", { since: "v0.2.0", changes })).toBe(
      `${notes("0.3.0")}\n\nIf you write extensions, these versions changed since v0.2.0:\n\n- ${changes[0]}\n- ${changes[1]}`,
    )
    expect(notes("0.3.0", { since: "v0.2.0", changes: [] })).toBe(notes("0.3.0"))
  })
})

describe("the release workflow", () => {
  const workflow = read(".github/workflows/release.yml")
  const [before = "", after = ""] = workflow.split(/^jobs:\n/m)
  const jobs = Object.fromEntries(
    after.split(/^(?= {2}[a-z]+:$)/m).map((text) => [text.slice(0, text.indexOf(":")).trim(), text]),
  )
  const where = (holds: (text: string) => boolean) => Object.keys(jobs).filter((name) => holds(jobs[name] ?? ""))
  const has = (text: string) => where((job) => job.includes(text))

  it("has the jobs the others are checked by", () => {
    expect(Object.keys(jobs)).toEqual(["build", "sign", "publish", "try"])
  })

  it("runs for a tag, a try, and by hand, and never for a pull request", () => {
    expect(before).toContain('tags: ["v*"]')
    expect(before).toContain('branches: ["release-try/**"]')
    expect(before).toContain("workflow_dispatch:")
    expect(workflow).not.toContain("pull_request")
  })

  it("puts the update helper in what both a release and a try are made from", () => {
    const steps = [
      "scripts/package build\n",
      "cargo build --release -p mozaic-update\n",
      "cp target/release/mozaic-update target/sdk/target/release/\n",
      "tar -cf built.tar target/sdk ",
    ]
    const places = steps.map((step) => jobs.build?.indexOf(step) ?? -1)
    expect(places).not.toContain(-1)
    expect(places).toEqual(places.toSorted((one, other) => one - other))
  })

  it("compares with the last stable release, in the two jobs that have the whole history", () => {
    expect(has("scripts/release.ts shapes target/release/mozaic\n")).toEqual(["build"])
    expect(has("scripts/release.ts notes ")).toEqual(["publish"])
    expect(has("fetch-depth: 0\n")).toEqual(["build", "publish"])
  })

  it("signs and publishes only for a pushed tag, and tries otherwise", () => {
    expect(has("\n    if: github.event_name == 'push' && github.ref_type == 'tag'\n")).toEqual(["sign", "publish"])
    expect(has("\n    if: github.event_name != 'push' || github.ref_type != 'tag'\n")).toEqual(["try"])
  })

  it("gives the version to both jobs that bundle, for every step", () => {
    const forEveryStep = /\n {4}env:\n {6}MOZAIC_VERSION: \$\{\{ needs\.build\.outputs\.version \}\}\n/
    expect(where((job) => forEveryStep.test(job))).toEqual(["sign", "try"])
  })

  it("signs on GitHub's own runner, the only job with secrets", () => {
    expect(has("environment:")).toEqual(["sign"])
    expect(has("secrets.")).toEqual(["sign"])
    expect(before).not.toContain("secrets.")
    expect(jobs.sign).toContain("\n    runs-on: macos-15\n")
  })

  it("uses the five secrets the guide says how to make", () => {
    const used = new Set(Array.from(workflow.matchAll(/secrets\.(\w+)/g), ([, name]) => name))
    const told = new Set(Array.from(read("docs/releasing.md").matchAll(/gh secret set (\w+)/g), ([, name]) => name))
    expect(used).toEqual(told)
    expect(used.size).toBe(5)
  })

  it("lets only the job without the certificate write to the repository", () => {
    expect(before).toContain("\npermissions:\n  contents: read\n")
    expect(where((job) => /\w+: write/.test(job))).toEqual(["publish"])
  })

  it("leaves a draft, of an app that passed every check", () => {
    const [checked = "", gathered = ""] = (jobs.sign ?? "").split("- name: Gather the release's files")
    expect(checked).toContain('scripts/release.ts verify "$APP" "$DMG"')
    expect(checked).toContain('scripts/release.ts smoke "$APP"')
    expect(gathered).toContain("name: release\n")
    expect(jobs.publish).toContain("\n    needs: [build, sign]\n")
    expect(jobs.publish).toMatch(/gh release create .* --draft --verify-tag /)
  })

  it("runs a bun that can ask a daemon its version, which 1.4.0 to 1.4.3 can't", () => {
    const versions = Array.from(workflow.matchAll(/bun-version: (.*)/g), ([, version]) => version)
    expect(new Set(versions)).toEqual(new Set(["1.4.5"]))
  })

  it("builds from nothing kept by another run", () => {
    expect(workflow).not.toMatch(/uses: .*cache/)
    expect(workflow.match(/no-cache: true/g)).toHaveLength(workflow.match(/uses: oven-sh\/setup-bun@/g)?.length ?? 0)
  })

  it("pins every action to a commit", () => {
    const used = Array.from(workflow.matchAll(/uses: (.*)/g), ([, action]) => action)
    expect(used.length).toBeGreaterThan(0)
    for (const action of used) expect(action).toMatch(/^[\w-]+\/[\w-]+@[0-9a-f]{40} # v\d+\.\d+\.\d+$/)
  })
})

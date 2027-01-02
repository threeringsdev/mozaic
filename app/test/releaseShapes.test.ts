import { describe, expect, it } from "vitest"
import { changesBetween, lastStable, problemsOf } from "../../scripts/releaseShapes.ts"

describe("the stable release before this one", () => {
  it("is the highest version, whatever order git lists them in", () => {
    expect(lastStable(["v0.10.0", "v0.2.0", "v0.9.1"])).toBe("v0.10.0")
  })

  it("is never a release candidate or a tag of another kind", () => {
    expect(lastStable(["v0.2.0", "v0.3.0-rc.1", "v0.3.0+build", "v9", "v-old", "0.4.0"])).toBe("v0.2.0")
  })

  it("isn't there before the first one", () => {
    expect(lastStable(["v0.2.0-rc.1"])).toBeUndefined()
  })
})

describe("what stops a release", () => {
  const changed = "extensions/git/wit/git.wit:2:1: `mozaic:git/status` changed since v0.2.0 (bump)"
  const unread = "extensions/web/wit/web.wit:2:1: it couldn't be compared with v0.2.0 (bump-uncompared)"
  const other = "extensions/git/src/lib.rs:4:1: this has no doc comment (docs)"
  const said = (status: number | null, lines: readonly string[], stderr = "") => ({
    status,
    stdout: lines.map((line) => `${line}\n`).join(""),
    stderr,
  })

  it("is a shape that changed without the version it needs, or one that couldn't be compared", () => {
    expect(problemsOf("git", said(1, [changed, other, unread]))).toEqual([changed, unread])
  })

  it("isn't another finding", () => {
    expect(problemsOf("git", said(1, [other]))).toEqual([])
    expect(problemsOf("git", said(0, ["extensions/git has nothing to fix"]))).toEqual([])
  })

  it.each([2, null])("is an extension that lint couldn't check, exit %s", (status) => {
    expect(problemsOf("git", said(status, [], "no such commit\n"))).toEqual(["git couldn't be checked: no such commit"])
  })
})

describe("the versions that changed", () => {
  it("are told apart as raised, new and gone, and the rest are left out", () => {
    const before = new Map([
      ["mozaic:agent", "0.13.0"],
      ["mozaic:git", "0.4.0"],
      ["mozaic:old", "0.1.0"],
    ])
    const now = new Map([
      ["mozaic:agent", "0.14.0"],
      ["mozaic:git", "0.4.0"],
      ["mozaic:updater", "0.2.0"],
    ])
    expect(changesBetween(before, now)).toEqual([
      "`mozaic:agent` 0.13.0 → 0.14.0",
      "`mozaic:updater` 0.2.0 is new",
      "`mozaic:old` is gone",
    ])
  })
})

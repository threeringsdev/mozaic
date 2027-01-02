import { existsSync } from "node:fs"
import path from "node:path"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { resolveFolders } from "../src/main/identity.ts"
import { scratch, script } from "./fakeDaemon.ts"

const electron = vi.hoisted(() => ({
  app: { isPackaged: true, name: "Mozaic", relaunch: () => {}, quit: () => {} },
  dialog: { showMessageBox: (_: unknown) => Promise.resolve({ response: 0 }) },
  BrowserWindow: class {
    static shown: unknown[] = []
    on() {}
    once() {}
    hide() {}
    loadFile(page: string, { query }: { query: unknown }) {
      electron.BrowserWindow.shown.push([page, query])
      return Promise.resolve()
    }
  },
}))

vi.mock("electron", () => electron)

const { opensAsUsual, updateHelper, updateHook } = await import("../src/main/updateHook.ts")

const LOG = "/Users/you/Library/Logs/Mozaic/update.log"
const MINUTE = 60_000
const HANGS = Symbol("hangs")

type Said = Record<string, unknown> | string | Error | typeof HANGS

const busy = { problem: "Claude is in the middle of something.", kind: "busy" }

const says = (answer: Said) => {
  if (answer === HANGS) return new Promise<string>(() => {})
  if (answer instanceof Error) return Promise.reject(answer)
  return Promise.resolve(typeof answer === "string" ? answer : `${JSON.stringify(answer)}\n`)
}

const opening = (helper: (args: readonly string[]) => Promise<string>) => {
  const happened: string[] = []
  const ended: { opens?: boolean } = {}
  let closed = () => {}
  const hook = updateHook({
    helper: (args) => {
      happened.push(args.join(" "))
      return helper(args)
    },
    log: LOG,
    open: () => {
      happened.push("small window opened")
      return {
        once: (_, listener) => {
          closed = listener
        },
        hide: () => happened.push("small window hidden"),
        destroy: () => {},
      }
    },
    tell: async ({ message, detail }) => {
      happened.push(`${message} | ${detail}`)
    },
    relaunch: () => happened.push("relaunched"),
    quit: () => happened.push("quit"),
  }).then((opens) => {
    ended.opens = opens
  })
  return { happened, ended, hook, closeIt: () => closed() }
}

const answering = (...answers: readonly Said[]) => {
  const left = [...answers]
  return opening(() => says(left.length > 1 ? (left.shift() as Said) : (left[0] as Said)))
}

const after = (milliseconds: number) => vi.advanceTimersByTimeAsync(milliseconds)

describe("what a starting window asks the update helper", () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] }))
  afterEach(() => vi.useRealTimers())

  const next = (what: string) => ({ do: what })

  it("opens as usual when there is nothing to install", async () => {
    const { happened, ended } = answering(next("open"))
    await after(0)
    expect(ended.opens).toBe(true)
    expect(happened).toEqual(["next"])
  })

  it.each([
    ["is missing", new Error("ENOENT")],
    ["says nothing", ""],
    ["says something else", "not JSON"],
    ["says null", "null"],
    ["says a word it doesn't know", next("dance")],
    ["refuses", { problem: "HOME isn't set.", kind: "other" }],
  ])("opens as usual when the helper %s", async (_, answer) => {
    const { happened, ended } = answering(answer)
    await after(0)
    expect(ended.opens).toBe(true)
    expect(happened).toEqual(["next"])
  })

  it("opens as usual when the helper hasn't answered in 15 seconds", async () => {
    const { ended } = answering(HANGS)
    await after(14_999)
    expect(ended.opens).toBeUndefined()
    await after(1)
    expect(ended.opens).toBe(true)
  })

  it("starts a staged update and waits for it in the small window, without opening", async () => {
    const { happened, ended } = answering(next("apply"), { started: "0.2.1" }, next("wait"))
    await after(5000)
    expect(happened.slice(0, 4)).toEqual(["next", "apply --when-quiet", "small window opened", "next"])
    expect(ended.opens).toBeUndefined()
  })

  it.each([
    ["Claude is busy", next("apply"), busy, next("apply")],
    ["the update is over by then", next("apply"), busy, next("open")],
    ["the helper says nothing more", next("apply"), "", ""],
    ["a run that was cut off is finished", next("resume"), "", next("open")],
  ])("opens as usual when %s", async (_, first, ran, again) => {
    const { happened, ended } = answering(first, ran, again)
    await after(0)
    expect(ended.opens).toBe(true)
    expect(happened).toHaveLength(3)
    expect(happened).not.toContain("small window opened")
  })

  it("opens as usual when installing has not begun in a minute", async () => {
    const { happened, ended } = answering(next("apply"), HANGS, next("apply"))
    await after(MINUTE - 1)
    expect(ended.opens).toBeUndefined()
    await after(1)
    expect(ended.opens).toBe(true)
    expect(happened).toEqual(["next", "apply --when-quiet", "next"])
  })

  it("waits when another run began in the meantime", async () => {
    const refusal = { problem: "Mozaic is already updating.", kind: "updating" }
    const { happened, ended } = answering(next("apply"), refusal, next("wait"))
    await after(0)
    expect(happened.at(-1)).toBe("small window opened")
    expect(ended.opens).toBeUndefined()
  })

  it("opens as usual once the helper has finished what was cut off", async () => {
    const { happened, ended } = answering(next("resume"), { finished: true })
    await after(0)
    expect(ended.opens).toBe(true)
    expect(happened).toEqual(["next", "resume"])
  })

  it("waits for a run that was cut off and goes on, then opens again", async () => {
    const { happened, ended } = answering(next("resume"), { started: "0.2.1" }, next("wait"), next("open"))
    await after(2000)
    expect(happened).toEqual(["next", "resume", "small window opened", "next", "next", "relaunched"])
    expect(ended.opens).toBe(false)
  })

  it.each([
    [
      "with the helper's sentence",
      { problem: "Mozaic needs 2 GB free to update.", kind: "other" },
      "Mozaic needs 2 GB free to update.",
    ],
    ["with the log when the helper said nothing", "", `The log is ${LOG}.`],
  ])("says that a run can't be finished, %s, and only quits", async (_, ran, detail) => {
    const { happened, ended } = answering(next("resume"), ran, next("resume"))
    await after(0)
    expect(happened).toEqual(["next", "resume", "next", `Mozaic couldn't finish its last update | ${detail}`, "quit"])
    expect(ended.opens).toBe(false)
  })

  it("doesn't open again and again for a run that stops each time it is resumed", async () => {
    const { happened, ended } = answering(next("resume"), { started: "0.2.1" }, next("wait"), next("resume"))
    await after(10 * MINUTE)
    expect(happened.slice(-3)).toEqual([
      "small window hidden",
      `Mozaic couldn't finish its last update | The log is ${LOG}.`,
      "quit",
    ])
    expect(happened).not.toContain("relaunched")
    expect(ended.opens).toBe(false)
  })

  it("finishes a run that was cut off while it waited by opening again", async () => {
    const { happened } = answering(next("wait"), next("resume"))
    await after(1000)
    expect(happened).toEqual(["next", "small window opened", "next", "relaunched"])
  })

  it("asks every second while it waits, and opens again once", async () => {
    const { happened, ended } = answering(next("wait"), next("wait"), next("wait"), next("open"))
    await after(999)
    expect(happened).toEqual(["next", "small window opened"])
    await after(1)
    expect(happened.at(-1)).toBe("next")
    await after(MINUTE)
    expect(happened).toEqual(["next", "small window opened", "next", "next", "next", "relaunched"])
    expect(ended.opens).toBe(false)
  })

  it("keeps waiting when the helper doesn't answer for a moment, as while the apps are exchanged", async () => {
    const { happened } = answering(next("wait"), "", new Error("ENOENT"), next("wait"))
    await after(5 * MINUTE)
    expect(happened).not.toContain("relaunched")
  })

  it("counts a helper's silence from its last answer", async () => {
    let asked = 0
    const { happened } = opening(() => says(asked++ % 40 === 0 ? next("wait") : ""))
    await after(5 * MINUTE)
    expect(happened).not.toContain("relaunched")
  })

  it.each<[string, Said]>([
    ["says nothing", ""],
    ["hangs", HANGS],
  ])("opens again when the helper %s for a minute", async (_, answer) => {
    const { happened } = answering(next("wait"), answer)
    await after(MINUTE - 1)
    expect(happened).not.toContain("relaunched")
    await after(20_000)
    expect(happened.at(-1)).toBe("relaunched")
  })

  it("says after 15 minutes that it is still updating, and only quits", async () => {
    const { happened, ended } = answering(next("wait"))
    await after(15 * MINUTE - 1)
    expect(happened).not.toContain("small window hidden")
    await after(1)
    expect(happened.slice(-3)).toEqual([
      "small window hidden",
      `Mozaic is still updating | Something may be wrong. The log is ${LOG}.`,
      "quit",
    ])
    await after(15 * MINUTE)
    expect(happened.at(-1)).toBe("quit")
    expect(ended.opens).toBe(false)
  })

  it("doesn't count the time your Mac was asleep", async () => {
    const { happened } = answering(next("wait"))
    await after(5 * MINUTE)
    vi.setSystemTime(Date.now() + 8 * 60 * MINUTE)
    await after(9 * MINUTE)
    expect(happened).not.toContain("quit")
    await after(2 * MINUTE)
    expect(happened.at(-1)).toBe("quit")
  })

  it("still gives up after 15 minutes when your Mac's clock is set back", async () => {
    const { happened } = answering(next("wait"))
    await after(5 * MINUTE)
    vi.setSystemTime(Date.now() - 8 * 60 * MINUTE)
    await after(11 * MINUTE)
    expect(happened.at(-1)).toBe("quit")
  })

  it("leaves the rest to the helper when you close the small window, since closing it quits", async () => {
    const { happened, ended, closeIt } = answering(next("wait"), next("wait"), next("open"))
    await after(1000)
    closeIt()
    await after(30 * MINUTE)
    expect(happened).toEqual(["next", "small window opened", "next"])
    expect(ended.opens).toBe(false)
  })
})

describe("no daemon starts while a run has not ended", () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] }))
  afterEach(() => vi.useRealTimers())

  const RUNS = ["says it started", "says it finished", "refuses", "stops with no word", "hangs"] as const
  const ENDS = ["ends", "is cut off", "never ends"] as const
  const cases = [true, false].flatMap((running) =>
    RUNS.flatMap((runs) => ENDS.map((ends) => ({ running, runs, ends }))),
  )

  it.each(cases)("when one is running: $running, resume $runs, and the run $ends", async ({ running, runs, ends }) => {
    const update = { exists: true, held: running }
    const end = () => {
      update.exists = ends !== "ends"
      update.held = ends === "never ends"
    }
    if (running) setTimeout(end, 5000)
    const resume = (): Said => {
      if (runs === "refuses") return { problem: "No.", kind: "other" }
      if (runs === "stops with no word") return ""
      if (runs === "says it finished") {
        update.exists = false
        return { finished: true }
      }
      update.held = true
      setTimeout(end, 5000)
      return runs === "hangs" ? HANGS : { started: "0.2.0" }
    }
    const next = () => ({ do: !update.exists ? "open" : update.held ? "wait" : "resume" })
    const { happened, ended } = opening(([command]) => says(command === "next" ? next() : resume()))
    await after(20 * MINUTE)
    expect(ended.opens).toBeDefined()
    if (ended.opens) expect(update.exists).toBe(false)
    expect(happened.filter((each) => each === "resume").length).toBeLessThanOrEqual(1)
  })
})

describe("which windows ask, and how", () => {
  afterEach(() => {
    electron.app.isPackaged = true
    vi.restoreAllMocks()
    vi.useRealTimers()
  })

  const folders = (data: string) =>
    resolveFolders({
      env: { MOZAIC_DATA_DIR: data },
      home: "/Users/you",
      packaged: true,
      choice: null,
      found: { marked: false, log: false, config: false },
    })

  it("names the helper's command and the three folders, and passes on what it says", async () => {
    const { dir } = scratch()
    const binary = script(dir, `printf '%s\\n' "$@"`)
    const said = await updateHelper(binary, folders("/d a"), process.env)(["apply", "--when-quiet"], 5000)
    expect(said.trim().split("\n")).toEqual([
      "apply",
      "--when-quiet",
      "--data",
      "/d a",
      "--config",
      "/Users/you/.config/mozaic",
      "--cache",
      "/d a/cache",
    ])
  })

  it("reads what a helper says as it refuses", async () => {
    const { dir } = scratch()
    const binary = script(dir, `echo '${JSON.stringify(busy)}'; exit 1`)
    const said = await updateHelper(binary, folders("/d"), process.env)(["next"], 5000)
    expect(JSON.parse(said)).toEqual(busy)
  })

  it("hears nothing from a helper that isn't there, and stops one that hangs", async () => {
    const { dir } = scratch()
    expect(await updateHelper(path.join(dir, "missing"), folders("/d"), process.env)(["next"], 5000)).toBe("")
    const binary = script(dir, "exec /bin/sleep 60")
    expect(await updateHelper(binary, folders("/d"), process.env)(["next"], 100)).toBe("")
  })

  it.each([
    ["a checkout's window", false, false],
    ["a test window of an installed app", true, true],
  ])("never asks for %s", async (_, packaged, test) => {
    electron.app.isPackaged = packaged
    const { dir } = scratch()
    const asked = path.join(dir, "asked")
    const helper = script(dir, `touch "${asked}"`)
    expect(await opensAsUsual({ helper, dist: "/dist", folders: folders("/d"), env: process.env, test })).toBe(true)
    expect(existsSync(asked)).toBe(false)
  })

  it("asks for an installed app's window", async () => {
    const { dir } = scratch()
    const asked = path.join(dir, "asked")
    const helper = script(dir, `touch "${asked}"`)
    const opens = opensAsUsual({ helper, dist: "/dist", folders: folders("/d"), env: process.env, test: false })
    expect(await opens).toBe(true)
    expect(existsSync(asked)).toBe(true)
  })

  it("says it is updating while it waits, then starts again and quits", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] })
    const happened: string[] = []
    vi.spyOn(electron.app, "relaunch").mockImplementation(() => happened.push("relaunch"))
    vi.spyOn(electron.app, "quit").mockImplementation(() => happened.push("quit"))
    const { dir } = scratch()
    const asked = path.join(dir, "asked")
    const helper = script(dir, `[ -e "${asked}" ] && echo '{"do":"open"}' || echo '{"do":"wait"}'; touch "${asked}"`)
    const opens = opensAsUsual({ helper, dist: "/dist", folders: folders("/d"), env: process.env, test: false })
    await vi.waitFor(() =>
      expect(electron.BrowserWindow.shown).toEqual([
        ["/dist/starting.html", { message: "Updating Mozaic", detail: "It opens again by itself." }],
      ]),
    )
    await after(1000)
    await vi.waitFor(() => expect(happened).toEqual(["relaunch", "quit"]))
    expect(await opens).toBe(false)
  })

  it("quits after a message whose only button is Quit", async () => {
    const shown = vi.spyOn(electron.dialog, "showMessageBox")
    const quit = vi.spyOn(electron.app, "quit")
    const { dir } = scratch()
    const helper = script(dir, `[ "$1" = next ] && echo '{"do":"resume"}'`)
    const opens = opensAsUsual({ helper, dist: "/dist", folders: folders("/d"), env: process.env, test: false })
    expect(await opens).toBe(false)
    expect(shown).toHaveBeenCalledExactlyOnceWith({
      type: "warning",
      message: "Mozaic couldn't finish its last update",
      detail: `The log is ${LOG}.`,
      buttons: ["Quit"],
    })
    expect(quit).toHaveBeenCalledOnce()
  })
})

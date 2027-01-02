import { execFile } from "node:child_process"
import path from "node:path"
import { app, dialog } from "electron"
import type { Folders } from "./identity.ts"
import { openStartingWindow, type SmallWindow, UPDATING, type Words } from "./startingWindow.ts"

const NEXT_MS = 15_000
const RUN_MS = 60_000
const ASKS_EVERY_MS = 1000
const SILENT_MS = 60_000
const WAITS_MS = 15 * 60_000

type Helper = (args: readonly string[], limitMs: number) => Promise<string>

type Answer = {
  readonly do?: unknown
  readonly started?: unknown
  readonly finished?: unknown
  readonly problem?: unknown
}

type Hook = {
  readonly helper: Helper
  readonly log: string
  readonly open: () => SmallWindow
  readonly tell: (words: Words) => Promise<unknown>
  readonly relaunch: () => void
  readonly quit: () => void
}

type Step = "open" | "apply" | "resume" | "wait" | "look again" | "unfinished"

const COMMANDS = { apply: ["apply", "--when-quiet"], resume: ["resume"] } as const

const parsed = (said: string): Answer => {
  try {
    return (JSON.parse(said) as Answer | null) ?? {}
  } catch {
    return {}
  }
}

const atFirst = ({ do: what }: Answer): Step =>
  what === "apply" || what === "resume" || what === "wait" ? what : "open"

const afterRunning = ({ started, finished }: Answer): Step => {
  if (started !== undefined) return "wait"
  return finished === undefined ? "look again" : "open"
}

const lookingAgain = ({ do: what }: Answer): Step => {
  if (what === "wait") return "wait"
  return what === "resume" ? "unfinished" : "open"
}

const sleep = (milliseconds: number) => new Promise<void>((resolve) => setTimeout(resolve, milliseconds))

export const updateHook = async ({ helper, log, open, tell, relaunch, quit }: Hook): Promise<boolean> => {
  const ask = async (args: readonly string[], limitMs: number) => {
    const said = helper(args, limitMs).catch(() => "")
    return parsed(await Promise.race([said, sleep(limitMs).then(() => "")]))
  }
  const next = () => ask(["next"], NEXT_MS)

  const onlyQuit = async (words: Words) => {
    await tell(words)
    quit()
  }

  const couldntFinish = (problem: unknown) =>
    onlyQuit({
      message: "Mozaic couldn't finish its last update",
      detail: typeof problem === "string" ? problem : `The log is ${log}.`,
    })

  const wait = async (resumed: boolean) => {
    const small = open()
    let closed = false
    small.once("closed", () => {
      closed = true
    })
    let waitedMs = 0
    let silentMs = 0
    while (waitedMs < WAITS_MS) {
      const askedAt = Date.now()
      await sleep(ASKS_EVERY_MS)
      const { do: what } = closed ? {} : await next()
      if (closed) return
      if (what === "resume" && resumed) {
        small.hide()
        return couldntFinish(undefined)
      }
      const tookMs = Math.min(Math.max(Date.now() - askedAt, ASKS_EVERY_MS), ASKS_EVERY_MS + NEXT_MS)
      waitedMs += tookMs
      silentMs = what === undefined ? silentMs + tookMs : 0
      if (silentMs >= SILENT_MS || (what !== undefined && what !== "wait")) return relaunch()
    }
    small.hide()
    return onlyQuit({
      message: "Mozaic is still updating",
      detail: `Something may be wrong. The log is ${log}.`,
    })
  }

  const first = atFirst(await next())
  let step = first
  let problem: unknown
  if (first === "apply" || first === "resume") {
    const ran = await ask(COMMANDS[first], RUN_MS)
    problem = ran.problem
    step = afterRunning(ran)
  }
  if (step === "look again") step = lookingAgain(await next())
  if (step === "wait") await wait(first === "resume")
  if (step === "unfinished") await couldntFinish(problem)
  return step === "open"
}

export const updateHelper =
  (binary: string, { data, config, cache }: Folders, env: NodeJS.ProcessEnv): Helper =>
  (args, limitMs) =>
    new Promise((resolve) => {
      execFile(
        binary,
        [...args, "--data", data, "--config", config, "--cache", cache],
        { env, timeout: limitMs, killSignal: "SIGKILL" },
        (_, said) => resolve(said),
      )
    })

type Opening = {
  readonly helper: string
  readonly dist: string
  readonly folders: Folders
  readonly env: NodeJS.ProcessEnv
  readonly test: boolean
}

export const opensAsUsual = async ({ helper, dist, folders, env, test }: Opening) => {
  if (!app.isPackaged || test) return true
  return updateHook({
    helper: updateHelper(helper, folders, env),
    log: path.join(path.dirname(folders.log), "update.log"),
    open: () => openStartingWindow(dist, { title: app.name, ...UPDATING }),
    tell: (words) => dialog.showMessageBox({ type: "warning", ...words, buttons: ["Quit"] }),
    relaunch: () => {
      app.relaunch()
      app.quit()
    },
    quit: () => app.quit(),
  })
}

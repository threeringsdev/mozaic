import { type ChildProcess, spawn, spawnSync } from "node:child_process"
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs"
import path from "node:path"
import { setTimeout as delay } from "node:timers/promises"
import { Effect } from "effect"
import { runningVersion } from "../app/src/main/daemon.ts"
import { compareVersions, parseVersion } from "../app/src/main/version.ts"
import { PROGRAMS } from "./release.ts"

type Environment = Record<string, string | undefined>
type Reply = {
  readonly id: number
  readonly result?: { readonly isError?: boolean; readonly content?: readonly { readonly text: string }[] }
}

const WAIT_MS = 180_000
const STOP_MS = 30_000
const COMMAND_MS = 60_000
const AGAIN_MS = 200
const LOG_LINES = 40

const SCRIPT = `const panels = await mozaic.workspace_workspaces({});
const about = await mozaic.catalog_about({name: 'git'});
const settings = await mozaic.mozaic_settings();
const shape = await mozaic.describe('workspace_workspaces');
return {workspaces: typeof panels, pkg: about.pkg, settings: settings.length > 0, answers: shape.answers.type};`

const asked = (id: number, method: string, params: object) => JSON.stringify({ jsonrpc: "2.0", id, method, params })
const scripted = (id: number, script: string) =>
  asked(id, "tools/call", { name: "mozaic_run_script", arguments: { script } })

const READS = [
  scripted(1, SCRIPT),
  scripted(2, "return await mozaic.terminal_run({command: 'ls'});"),
  asked(3, "tools/list", {}),
]

const environment = (home: string, inherited: Environment): Environment => ({
  ...Object.fromEntries(Object.entries(inherited).filter(([name]) => !name.startsWith("MOZAIC_"))),
  HOME: home,
  MOZAIC_DATA_DIR: path.join(home, "data"),
  MOZAIC_CONFIG_DIR: path.join(home, "config"),
  MOZAIC_CACHE_DIR: path.join(home, "cache"),
  CLAUDE_CONFIG_DIR: path.join(home, "claude"),
  CLAUDE_PROJECT_DIR: path.join(home, "project"),
})

const ended = (daemon: ChildProcess) => daemon.exitCode !== null || daemon.signalCode !== null

const isVersion = (text: string, version: string) => {
  const [said, expected] = [parseVersion(text), parseVersion(version)]
  return said !== null && expected !== null && compareVersions(said, expected) === 0
}

const answered = async (daemon: ChildProcess, socket: string, version: string, waitMs: number) => {
  const deadline = Date.now() + waitMs
  while (Date.now() < deadline) {
    if (ended(daemon)) throw new Error("mozaicd stopped before it answered")
    const running = await Effect.runPromise(runningVersion(socket))
    if (running.kind === "silent") throw new Error("mozaicd doesn't say its version")
    if (running.kind === "said") {
      if (isVersion(running.text, version)) return
      throw new Error(`mozaicd says it is ${running.text}, not ${version}`)
    }
    await delay(AGAIN_MS)
  }
  throw new Error(`mozaicd didn't answer within ${waitMs / 1000} seconds`)
}

const answerOf = (program: string, args: readonly string[], env: Environment, input = "") => {
  const { error, status, stdout, stderr } = spawnSync(program, args, {
    encoding: "utf8",
    env,
    input,
    timeout: COMMAND_MS,
  })
  if (error) throw error
  if (status !== 0) throw new Error(`mozaic ${args.join(" ")} failed: ${stderr.trim()}`)
  return stdout.trim()
}

const checkHealth = (mozaic: string, env: Environment) => {
  const said = answerOf(mozaic, ["health"], env)
  if (!said.startsWith("writer ok")) throw new Error(`mozaic health says: ${said}`)
}

const checkReads = (mozaic: string, env: Environment) => {
  const lines = answerOf(mozaic, ["mcp", "reads"], env, `${READS.join("\n")}\n`).split("\n")
  const replies: Reply[] = lines.filter(Boolean).map((line) => JSON.parse(line))
  const [read, refused, listed] = [1, 2, 3].map((id) => replies.find((reply) => reply.id === id)?.result)
  if (!read || !refused || !listed) throw new Error("mozaic_run_script didn't answer")
  const text = read.content?.[0]?.text ?? ""
  if (read.isError) throw new Error(`mozaic_run_script failed: ${text}`)
  const { pkg, settings, answers } = JSON.parse(text)
  if (pkg !== "mozaic:git" || settings !== true || answers !== "array")
    throw new Error(`mozaic_run_script answered ${text}`)
  if (!refused.isError) throw new Error("mozaic_run_script ran a tool that sends something out")
}

const stop = async (daemon: ChildProcess) => {
  if (ended(daemon) || daemon.pid === undefined) return
  const exited = new Promise((resolve) => daemon.once("exit", resolve))
  daemon.kill("SIGTERM")
  const killing = setTimeout(() => daemon.kill("SIGKILL"), STOP_MS)
  await exited
  clearTimeout(killing)
}

const started = (binary: string, env: Environment, log: string) => {
  const output = openSync(log, "a")
  const daemon = spawn(binary, [], { env, stdio: ["ignore", output, output] })
  closeSync(output)
  const running = new Promise<void>((resolve, reject) => daemon.once("spawn", resolve).once("error", reject))
  return { daemon, running }
}

const lastLines = (log: string) => readFileSync(log, "utf8").trim().split("\n").slice(-LOG_LINES).join("\n")

export const smoke = async (app: string, version: string, { waitMs = WAIT_MS } = {}) => {
  const home = mkdtempSync("/tmp/mz-smoke-")
  const env = environment(home, process.env)
  const programs = path.join(path.resolve(app), PROGRAMS)
  const mozaic = path.join(programs, "mozaic")
  const log = path.join(home, "mozaicd.log")
  const { daemon, running } = started(path.join(programs, "mozaicd"), env, log)
  try {
    await running
    await answered(daemon, path.join(home, "data/mozaicd.sock"), version, waitMs)
    checkHealth(mozaic, env)
    checkReads(mozaic, env)
  } catch (error) {
    throw new Error(`${error instanceof Error ? error.message : error}\n${lastLines(log)}`)
  } finally {
    await stop(daemon)
    rmSync(home, { recursive: true, force: true })
  }
}

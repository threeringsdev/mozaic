import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { createRequire } from "node:module"
import path from "node:path"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { smoke } from "../../scripts/releaseSmoke.ts"
import { scratch } from "./fakeDaemon.ts"

const WS = createRequire(import.meta.url).resolve("ws")
const ANSWERS = { pkg: "mozaic:git", settings: true, answers: "array" }

const reply = (id: number, result: unknown) => JSON.stringify({ jsonrpc: "2.0", id, result })
const said = (text: string, isError?: boolean) => ({ content: [{ type: "text", text }], isError })
const READS = [
  reply(1, said(JSON.stringify(ANSWERS))),
  reply(2, said("a script can't call terminal_run, as it sends something out", true)),
  reply(3, { tools: [{ name: "mozaic_run_script" }] }),
]

const serve = (dir: string, version: string) => `
  const fs = require("fs")
  const { MOZAIC_DATA_DIR: data } = process.env
  fs.writeFileSync(${JSON.stringify(path.join(dir, "ran.json"))}, JSON.stringify({ pid: process.pid, env: process.env }))
  const server = require("http").createServer()
  new (require(${JSON.stringify(WS)}).WebSocketServer)({ server }).on("headers", (sent) => sent.push("x-mozaic-version: ${version}"))
  fs.mkdirSync(data, { recursive: true })
  server.listen(data + "/mozaicd.sock")
`

const alive = (pid: number) => {
  try {
    return process.kill(pid, 0)
  } catch {
    return false
  }
}

describe("trying a packaged app", () => {
  let dir: string
  let app: string

  const program = (name: string, body: string) => {
    const file = path.join(app, "Contents/Resources/sdk/target/release", name)
    mkdirSync(path.dirname(file), { recursive: true })
    writeFileSync(file, `#!/bin/sh\n${body}\n`)
    chmodSync(file, 0o755)
  }

  const daemonSaying = (version: string) => {
    writeFileSync(path.join(dir, "serve.cjs"), serve(dir, version))
    program("mozaicd", `exec "${process.execPath}" "${dir}/serve.cjs"`)
  }

  const commands = ({ health = "writer ok, last seq 3, fold memory 0 bytes", reads = READS } = {}) => {
    writeFileSync(path.join(dir, "reads"), `${reads.join("\n")}\n`)
    program("mozaic", `case "$1 $2" in "mcp reads") cat "${dir}/reads" ;; "health ") echo "${health}" ;; esac`)
  }

  const ran = (): { pid: number; env: Record<string, string> } =>
    JSON.parse(readFileSync(path.join(dir, "ran.json"), "utf8"))

  const trying = (waitMs = 10_000) => smoke(app, "0.2.0-rc.1", { waitMs })

  beforeEach(() => {
    dir = scratch().dir
    app = path.join(dir, "Mozaic.app")
    daemonSaying("0.2.0-rc.1+ebc68aef1234")
    commands()
  })

  afterEach(() => vi.unstubAllEnvs())

  it("passes one that answers, and stops its daemon and removes its folders", async () => {
    await trying()
    const { pid, env } = ran()
    expect(alive(pid)).toBe(false)
    expect(existsSync(env.HOME ?? "")).toBe(false)
  })

  it("keeps to folders of its own, short enough for a socket, whatever Mozaic it is started from", async () => {
    vi.stubEnv("MOZAIC_SOCKET", "/real/mozaicd.sock")
    vi.stubEnv("MOZAIC_SDK", "/real")
    await trying()
    const { env } = ran()
    const home = env.HOME ?? ""
    expect(home).toMatch(/^\/tmp\/mz-smoke-\w{6}$/)
    const names = ["MOZAIC_DATA_DIR", "MOZAIC_CONFIG_DIR", "MOZAIC_CACHE_DIR"]
    for (const name of [...names, "CLAUDE_CONFIG_DIR", "CLAUDE_PROJECT_DIR"]) expect(env[name]).toMatch(`${home}/`)
    expect(Object.keys(env).filter((name) => name.startsWith("MOZAIC_"))).toHaveLength(names.length)
  })

  it("fails one that says another version", async () => {
    daemonSaying("0.1.0+ebc68aef1234")
    await expect(trying()).rejects.toThrow("mozaicd says it is 0.1.0+ebc68aef1234, not 0.2.0-rc.1")
    expect(alive(ran().pid)).toBe(false)
  })

  it("fails one whose daemon stops, with what it said", async () => {
    program("mozaicd", "echo 'no such library' >&2; exit 1")
    await expect(trying()).rejects.toThrow(/mozaicd stopped before it answered\n.*no such library/s)
  })

  it("fails one that isn't there", async () => {
    app = path.join(dir, "Other.app")
    await expect(trying()).rejects.toThrow("ENOENT")
  })

  it("fails one that never answers", async () => {
    program("mozaicd", "exec sleep 30")
    await expect(trying(300)).rejects.toThrow("mozaicd didn't answer within 0.3 seconds")
  })

  it("fails one that can't write", async () => {
    commands({ health: "writer stuck, last seq 3, fold memory 0 bytes" })
    await expect(trying()).rejects.toThrow("mozaic health says: writer stuck")
    expect(alive(ran().pid)).toBe(false)
  })

  it.each([
    ["a script that fails", [reply(1, said("no engine", true)), ...READS.slice(1)], "no engine"],
    ["a script that isn't answered", READS.slice(1), "mozaic_run_script didn't answer"],
    ["a script that reads something else", [reply(1, said("{}")), ...READS.slice(1)], "mozaic_run_script answered {}"],
    [
      "a script that sends something out",
      [...READS.slice(0, 1), reply(2, said("ok")), ...READS.slice(2)],
      "ran a tool that sends",
    ],
  ])("fails one with %s", async (_, reads, problem) => {
    commands({ reads })
    await expect(trying()).rejects.toThrow(problem)
  })
})

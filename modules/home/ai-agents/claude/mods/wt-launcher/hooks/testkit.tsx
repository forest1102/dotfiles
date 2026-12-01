// テスト用の土台。git と Claude Code のイベントを偽物で答える

import type { Offered } from '../types'
import { DEFAULTS } from './core/config'
import { INITIAL } from './core/flow'
import type { Flow, GitResult, Plan } from './core/plan'

const COMPOSER = { kind: 'composer' } as const

export const START = { cwd: '/r/app', surface: 'terminal', isInteractive: true } as const

const BAND = {
  plugin: 'wt-launcher',
  component: 'AbovePrompt',
  props: { hasSurvey: false, isCollapsed: false, isWorking: false, maxRows: 4, bodyColumns: 80, scroll: { offset: 0, bodyRows: 4 }, view: {} },
} as const

export type Opts = {
  // main の worktree のルート。null は git のリポジトリの外
  repo?: string | null
  // main の下の linked worktree の中でセッションが動いている
  linked?: boolean
  turns?: number
  branches?: string[]
  refs?: string[]
  // origin/main のようなリモートの追跡ブランチ、origin/HEAD が指す先、今いるブランチ（null は detached）
  remotes?: string[]
  originHead?: string | null
  head?: string | null
  paths?: string[]
  projectConfig?: string
  modelReply?: string
  modelThrows?: boolean
  failAdd?: string
  // throw は $.tool.call 自体が reject する
  enter?: 'ok' | 'error' | 'deny' | 'throw'
  // git だけが「もうある」と答える置き場所（fs.exists の確認のあとで起きる競合）
  gitTakenPaths?: string[]
  // 大文字小文字だけ違うブランチを同じものとして扱う（macOS の既定のファイルシステム）
  ignoreCase?: boolean
  // 最初の worktree add の直前に他者が作るブランチ（確かめたあとに起きる競合）
  racedBranches?: string[]
  // git は知っているが一覧には出ないブランチ（一覧の読み取りと確認の間のずれ）
  unlistedBranches?: string[]
  // git を動かす前に待つこと（待つ間に帯が描き直されるなどの再現）
  beforeGit?: (args: string[]) => Promise<unknown>
  // この git のサブコマンドを動かすと例外になる（後始末の失敗など、手順の外で起きる失敗）
  gitThrows?: string
  // EnterWorktree の待ちの間に起きること（帯の再描画など）
  during?: () => Promise<unknown>
}

// git が ref として拒む形のうち、テストに出てくるもの
const INVALID_REF = /[ ~^:?*[\\]|\.\.|@\{|\/\/|^-|\/$|\.$|\.lock$/

const done = (exitCode: number, stdout = '', stderr = ''): GitResult => ({ exitCode, stdout, stderr })

// 本物の git の結果の形（終了コード・stderr の最後の行・失敗しても残るもの）を、記録してあるとおりに返す。
// どこまで本物と同じかは infrastructure/divert.test.ts の contract が確かめる
export class FakeGit {
  // cwd は後始末が main のルートで走ることの確認に使う
  readonly calls: { args: string[]; cwd: string | undefined }[] = []
  readonly branches: Set<string>
  readonly refs: Set<string>
  readonly remotes: string[]
  readonly originHead: string | null
  readonly head: string | null
  private readonly ignoreCase: boolean
  readonly worktrees: { branch: string; path: string; base: string }[] = []
  // upstream が付いたブランチ（remote の名前）
  readonly tracking = new Map<string, string>()
  private raced: string[]
  private readonly unlisted: Set<string>
  // 成功した後始末の記録
  readonly removed: string[] = []
  readonly deleted: string[] = []
  // 設定すると worktree add が何も作らずこの理由で失敗する
  failAdd: string | undefined

  constructor(
    readonly repo: string | null,
    fixture: { branches?: readonly string[]; refs?: readonly string[]; remotes?: readonly string[]; originHead?: string | null; head?: string | null; ignoreCase?: boolean; raced?: readonly string[]; unlisted?: readonly string[] } = {},
    private readonly sessionCwd: string | null = repo,
    private readonly isTaken: (path: string) => boolean = () => false,
  ) {
    this.branches = new Set(fixture.branches ?? ['main'])
    this.refs = new Set(fixture.refs ?? ['origin/HEAD', 'main', 'HEAD'])
    this.remotes = [...(fixture.remotes ?? [])]
    this.originHead = fixture.originHead ?? null
    this.head = fixture.head === undefined ? 'main' : fixture.head
    this.ignoreCase = fixture.ignoreCase ?? false
    this.raced = [...(fixture.raced ?? [])]
    this.unlisted = new Set(fixture.unlisted ?? [])
  }

  get commands(): string[][] {
    return this.calls.map(call => call.args)
  }

  // 本物と同じく、HEAD は git を動かした場所の worktree のもの
  private sha(ref: string, cwd: string | undefined): string {
    return ref === 'HEAD' && (cwd ?? this.sessionCwd) !== this.repo ? 'sha-linked' : 'sha-main'
  }

  private same(a: string, b: string): boolean {
    return this.ignoreCase ? a.toLowerCase() === b.toLowerCase() : a === b
  }

  // 既存のローカルブランチのうち、この名前に当たるもの
  private local(name: string): string | undefined {
    return [...this.branches].find(other => this.same(other, name))
  }

  private knows(ref: string): boolean {
    if (ref.startsWith('refs/heads/')) return this.local(ref.slice('refs/heads/'.length)) !== undefined
    return this.refs.has(ref) || this.local(ref) !== undefined || this.remotes.includes(ref)
  }

  run(args: string[], cwd?: string): GitResult {
    this.calls.push({ args, cwd })
    if (this.repo === null) return done(128, '', 'fatal: not a git repository')
    const [sub, a] = args
    if (sub === 'rev-parse' && a === '--short') return done(0, 'abc1234\n')
    if (sub === 'rev-parse') {
      const ref = (args[3] ?? '').replace('^{commit}', '')
      return this.knows(ref) ? done(0, `${this.sha(ref, cwd)}\n`) : done(1)
    }
    if (sub === 'check-ref-format') {
      const name = args[2] ?? ''
      return INVALID_REF.test(name) ? done(128, '', `fatal: '${name}' is not a valid branch name\n`) : done(0, `${name}\n`)
    }
    if (sub === 'for-each-ref' && args.includes('refs/remotes')) {
      const lines = [...this.branches].map(name => `refs/heads/${name}\t`)
      if (this.originHead !== null) lines.push(`refs/remotes/origin/HEAD\trefs/remotes/${this.originHead}`)
      lines.push(...this.remotes.map(name => `refs/remotes/${name}\t`))
      return done(0, lines.map(line => `${line}\n`).join(''))
    }
    if (sub === 'config') {
      const remote = this.tracking.get((args[2] ?? '').replace(/^branch\.(.*)\.remote$/, '$1'))
      return remote === undefined ? done(1) : done(0, `${remote}\n`)
    }
    if (sub === 'branch' && a === '--show-current') return done(0, this.head === null ? '' : `${this.head}\n`)
    if (sub === 'for-each-ref') return done(0, [...this.branches].filter(name => !this.unlisted.has(name)).map(name => `${name}\n`).join(''))
    if (sub === 'worktree' && a === 'add') {
      const rest = args.indexOf('--')
      return this.add(args[args.indexOf('-b') + 1]!, args[rest + 1]!, args[rest + 2]!, !args.includes('--no-track'), cwd)
    }
    if (sub === 'worktree' && a === 'remove') return this.remove(args[4]!)
    if (sub === 'branch' && a === '-D') return this.drop(args[3]!)
    return done(1, '', `unexpected ${args.join(' ')}`)
  }

  private add(branch: string, path: string, base: string, tracks: boolean, cwd: string | undefined): GitResult {
    for (const other of this.raced.splice(0)) this.branches.add(other)
    if (this.failAdd !== undefined) return done(128, '', `fatal: ${this.failAdd}\n`)
    if (!this.knows(base)) return done(128, '', `fatal: invalid reference: ${base}\n`)
    const preparing = `Preparing worktree (new branch '${branch}')\n`
    const clashes = [...this.branches].some(other => this.same(other, branch) || this.same(other.slice(0, branch.length + 1), `${branch}/`) || this.same(branch.slice(0, other.length + 1), `${other}/`))
    if (clashes) return done(255, '', `${preparing}fatal: a branch named '${branch}' already exists\n`)
    // 本物の git は、先に作ったブランチを残したまま path の重複で失敗する
    this.branches.add(branch)
    if (tracks && this.remotes.includes(base)) this.tracking.set(branch, base.split('/')[0]!)
    if (this.isTaken(path) || this.worktrees.some(tree => tree.path === path)) return done(128, '', `${preparing}fatal: '${path}' already exists\n`)
    this.worktrees.push({ branch, path, base: base === 'HEAD' ? this.sha('HEAD', cwd) : base })
    return done(0, '', `${preparing}HEAD is now at 0cf044e i\n`)
  }

  private remove(path: string): GitResult {
    const index = this.worktrees.findIndex(tree => tree.path === path)
    if (index < 0) return done(128, '', `fatal: '${path}' is not a working tree\n`)
    this.worktrees.splice(index, 1)
    this.removed.push(path)
    return done(0)
  }

  private drop(branch: string): GitResult {
    const found = this.local(branch)
    if (found === undefined) return done(1, '', `error: branch '${branch}' not found\n`)
    // 大文字小文字を区別しないときは、名前が違っても当たったほうが消える（本物の git と同じ）
    this.branches.delete(found)
    this.tracking.delete(found)
    this.deleted.push(branch)
    return done(0, `Deleted branch ${branch} (was 0cf044e).\n`)
  }
}

const ENTER_ERRORS = { error: 'boom', deny: 'not allowed' } as const

// 外の世界の偽物ひとまとめ。bed（$ を通す）と drive（core の手順を直接動かす）が同じものを使う
export function makeWorld(opts: Opts = {}) {
  const repo = opts.repo === undefined ? '/r/app' : opts.repo
  const paths = new Set(opts.paths ?? [])
  const sessionCwd = repo === null ? '/tmp' : opts.linked ? `${repo}/.claude/worktrees/x` : repo
  const taken = new Set(opts.gitTakenPaths ?? [])
  const git = new FakeGit(repo, { branches: opts.branches, refs: opts.refs, remotes: opts.remotes, originHead: opts.originHead, head: opts.head, ignoreCase: opts.ignoreCase, raced: opts.racedBranches, unlisted: opts.unlistedBranches }, sessionCwd, path => paths.has(path) || taken.has(path))
  git.failAdd = opts.failAdd
  return {
    repo,
    sessionCwd,
    git,
    paths,
    modelReply: opts.modelThrows ? null : (opts.modelReply ?? '{"branch":"fix/login"}'),
    enter: opts.enter ?? 'ok',
    entered: [] as string[],
    now: 1_772_000_000_000,
    flow: INITIAL as Flow,
  }
}

type World = ReturnType<typeof makeWorld>

export const OFFERED: Offered = { root: '/r/app', settings: { ...DEFAULTS, branch_prefix: 'wt/' }, warnings: [] }

// core の手順を偽の世界でそのまま最後まで動かす。外への頼みは偽物が答え、例外は手順の中へ投げ返す
export function drive<T>(plan: Plan<T>, w: World): T {
  let step = plan.next()
  while (!step.done) {
    const op = step.value
    let reply: unknown
    try {
      switch (op.op) {
        case 'git':
          reply = w.git.run(op.args, op.cwd)
          break
        case 'model':
          reply = w.modelReply
          break
        case 'exists':
          reply = w.paths.has(op.path)
          break
        case 'enter':
          w.entered.push(op.path)
          if (w.enter === 'throw') throw new Error('crash')
          reply = w.enter === 'ok' ? null : ENTER_ERRORS[w.enter]
          break
        case 'context':
          reply = { home: '/home/u', now: w.now }
          break
        case 'save':
          w.flow = op.flow
          break
      }
    } catch (err) {
      step = plan.throw(err)
      continue
    }
    step = plan.next(reply)
  }
  return step.value
}

export function bed(on: any, opts: Opts = {}) {
  const w = makeWorld(opts)
  const { repo, sessionCwd, git, paths } = w
  const reached: string[] = []
  const inits: unknown[] = []

  on('clock.now', () => ({ value: w.now }))
  on('session.cwd', () => ({ value: sessionCwd }))
  on('session.repo', () => ({ value: repo === null ? null : { root: repo, remote: null, internal: false, allowlisted: null } }))
  on('session.turns', () => ({ value: opts.turns ?? 0 }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('env.get', (_: any, e: any) => ({ value: e.name === 'HOME' ? '/home/u' : undefined }))
  on('fs.exists', (_: any, e: any) => ({ value: paths.has(e.path) }))
  on('fs.read', (_: any, e: any) => {
    if (e.path === `${repo}/.claude/wt-launcher.json` && opts.projectConfig !== undefined) return { value: opts.projectConfig }
    throw new Error('ENOENT')
  })
  on('model.complete', () => {
    if (opts.modelThrows) throw new Error('timeout')
    return { value: { isAnswered: true, text: w.modelReply, usage: { input_tokens: 1, output_tokens: 1, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 } } }
  })
  on('tool.call', async (_: any, e: any) => {
    w.entered.push(e.path)
    await opts.during?.()
    if (w.enter === 'throw') throw new Error('crash')
    if (w.enter === 'deny') return { deny: ENTER_ERRORS.deny }
    if (w.enter === 'error') return { isError: true, result: ENTER_ERRORS.error, text: ENTER_ERRORS.error }
    return { result: { worktreePath: e.path, message: 'ok' } }
  })
  on('prompt.submit', (_: any, e: any) => {
    reached.push(e.text)
    return { text: e.text }
  })
  on('ui.toast', () => ({ value: undefined }))
  on('ui.render', { component: 'SessionMode' }, ($: any, e: any) => {
    const { Text } = $.ui.resolve(e)
    return <Text dimColor>{e.props.modes.join(' & ')}</Text>
  })
  on('process.run', async (_: any, e: any) => {
    const [, ...args] = e.argv as string[]
    await opts.beforeGit?.(args)
    inits.push(e.init)
    if (opts.gitThrows !== undefined && args.includes(opts.gitThrows)) throw new Error('spawn failed')
    return { value: { ...git.run(args, e.init?.cwd), isStdoutTruncated: false, isStderrTruncated: false } }
  })

  return { git, inits, created: git.worktrees, removed: git.removed, deleted: git.deleted, entered: w.entered, reached, branches: git.branches }
}

export function typed($: any, input: Record<string, unknown>): Promise<any> {
  return $.prompt.submit({ wait: false, origin: COMPOSER, ...input })
}

export async function mountBand($: any, props: Record<string, unknown> = {}) {
  return $.ui.mount({ ...BAND, props: { ...BAND.props, ...props }, surface: 'terminal' })
}

// band を描かせて、出すかどうかを決めさせる。選ぶなら hotkey のボタンを押す
export async function render($: any, pick?: 'toggle') {
  const ui = await mountBand($)
  if (pick === 'toggle') await ui.press({ key: 'worktree' })
  const label = (await ui.find({ key: 'worktree' }))?.props.label as string | undefined
  await ui.unmount()
  return label
}

export async function footerText($: any): Promise<string> {
  const ui = await $.ui.mount({ plugin: 'wt-launcher', surface: 'terminal', component: 'SessionMode', props: { modes: [] } })
  const text = (await ui.find({ type: 'Text' }))?.text ?? ''
  await ui.unmount()
  return text
}

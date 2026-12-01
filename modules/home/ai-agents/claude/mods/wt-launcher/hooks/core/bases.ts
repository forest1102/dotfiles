import type { BaseChoices, BaseOption } from '../../types'
import { ask } from './plan'
import type { Plan } from './plan'

export type Refs = { locals: string[]; remotes: string[]; originHead: string | null }

// 一覧が長くなりすぎないよう、最近のコミット順で各グループの上位だけを出す
export const GROUP_LIMIT = 20

const HEADS = 'refs/heads/'
const REMOTES = 'refs/remotes/'

// `git for-each-ref --format=%(refname)%09%(symref) refs/heads refs/remotes` の出力。
// どの remote の HEAD も候補にしない（先頭に出す既定の分は originHead として別に持つ）
function parseRefs(output: string): Refs {
  const refs: Refs = { locals: [], remotes: [], originHead: null }
  for (const line of output.split('\n')) {
    const [name = '', symref = ''] = line.split('\t')
    if (name.startsWith(HEADS)) refs.locals.push(name.slice(HEADS.length))
    else if (name.startsWith(REMOTES)) {
      const short = name.slice(REMOTES.length)
      if (short === 'origin/HEAD') refs.originHead = symref.startsWith(REMOTES) ? symref.slice(REMOTES.length) : null
      else if (!short.endsWith('/HEAD')) refs.remotes.push(short)
    }
  }
  return refs
}

// 並びは、既定、今の HEAD、ローカル、リモートの追跡ブランチ。同じ値は先に出た方だけ残す。
// head は今いる worktree のブランチ名、detached のときは短いコミット名
export function buildBases(setting: string, refs: Refs, head: string): BaseChoices {
  // 設定の worktree_base が指す起点。default-branch は実際の名前（origin/main など）に直す。
  // 見つからないときは設定の値のまま残し、作るときに「見つからない」と失敗させる
  const initial =
    setting === 'head'
      ? 'HEAD'
      : setting !== 'default-branch'
        ? setting
        : (refs.originHead ?? ['main', 'master'].find(name => refs.locals.includes(name)) ?? 'origin/HEAD')
  const label = (value: string) => (value === 'HEAD' && head !== '' ? `HEAD (${head})` : value)
  const values = [initial, 'HEAD', ...refs.locals.slice(0, GROUP_LIMIT), ...refs.remotes.slice(0, GROUP_LIMIT)]
  const options: BaseOption[] = [...new Set(values)].map(value => ({ value, label: label(value) }))
  return { initial, options }
}

// 一覧を読めなかったとき（for-each-ref が失敗）は null
export function* readBases(setting: string): Plan<BaseChoices | null> {
  const listed = yield* ask<'git'>({
    op: 'git',
    args: ['for-each-ref', '--sort=-committerdate', '--format=%(refname)%09%(symref)', 'refs/heads', 'refs/remotes'],
  })
  if (listed.exitCode !== 0) return null
  const refs = parseRefs(listed.stdout)
  const current = yield* ask<'git'>({ op: 'git', args: ['branch', '--show-current'] })
  let head = current.exitCode === 0 ? current.stdout.trim() : ''
  if (head === '') {
    const short = yield* ask<'git'>({ op: 'git', args: ['rev-parse', '--short', 'HEAD'] })
    head = short.exitCode === 0 ? short.stdout.trim() : ''
  }
  return buildBases(setting, refs, head)
}

import type { Settings } from '../../types'
import { expandPath, isInside, isTemplate } from './worktree'

export const DEFAULTS: Settings = {
  worktree_path: '{repo}/.claude/worktrees/{name}',
  worktree_base: 'default-branch',
  worktree_default: 'continue',
  branch_prefix: '',
  branch_instructions: '',
  generation_model: 'haiku',
}

const text = (value: unknown): string | undefined => (typeof value === 'string' && value.trim() !== '' ? value.trim() : undefined)

// 値が正しくなければ undefined を返し、下の層の値に倒す。`-` で始まる値は git の引数として読まれてしまうので無効
const VALID: { [K in keyof Settings]: (value: unknown) => Settings[K] | undefined } = {
  worktree_path: value => {
    const path = text(value)
    return path !== undefined && isTemplate(path) ? path : undefined
  },
  worktree_base: value => {
    const base = text(value)
    return base !== undefined && !base.startsWith('-') ? base : undefined
  },
  worktree_default: value => (value === 'create' || value === 'continue' ? value : undefined),
  branch_prefix: value => (typeof value === 'string' && !value.startsWith('-') ? value : undefined),
  branch_instructions: value => (typeof value === 'string' ? value : undefined),
  generation_model: text,
}

const KEYS = Object.keys(DEFAULTS) as (keyof Settings)[]

function parseProject(raw: string | null, warnings: string[]): Record<string, unknown> {
  if (raw === null) return {}
  try {
    const value: unknown = JSON.parse(raw)
    if (value !== null && typeof value === 'object' && !Array.isArray(value)) return value as Record<string, unknown>
  } catch {
    // 下の警告にまとめる
  }
  warnings.push('.claude/wt-launcher.json is not a JSON object; ignored.')
  return {}
}

// 既定 < ユーザー設定 < プロジェクトの .claude/wt-launcher.json。
// プロジェクトのファイルは信頼できないリポジトリが書けるので、worktree_path は展開後に repo の中に収まるときだけ採る
export function resolveSettings(
  options: Readonly<Record<string, unknown>>,
  projectText: string | null,
  root: string,
  home: string,
): { settings: Settings; warnings: string[] } {
  const warnings: string[] = []
  const project = parseProject(projectText, warnings)
  const settings = { ...DEFAULTS }
  for (const key of KEYS) {
    const fromProject = VALID[key](project[key])
    const isOutside =
      key === 'worktree_path' && fromProject !== undefined && !isInside(root, expandPath(fromProject, { repo: root, branch: 'x', home }))
    if (isOutside) warnings.push('worktree_path in .claude/wt-launcher.json is outside the repository; ignored.')
    const value = isOutside ? undefined : fromProject
    Object.assign(settings, { [key]: value ?? VALID[key](options[key]) ?? DEFAULTS[key] })
  }
  return { settings, warnings }
}

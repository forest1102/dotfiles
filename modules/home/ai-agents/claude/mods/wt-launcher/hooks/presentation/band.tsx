import { atom, read, update } from 'claude-code'
import type { EngineInterface, On, PluginOptions } from 'claude-code'

import type { BaseChoices, Choice, Offered } from '../../types'
import { flipped, selected, shouldOffer } from '../core/flow'
import type { Flow } from '../core/plan'
import { inspectRepo, loadBases, loadSettings } from '../infrastructure/divert'

// 状態の宣言は、読み書きするファイルごとに必要（検証が同じファイルの const だけを読む）
const handled = atom({ plugin: 'wt-launcher', key: 'handled' } as const, false)
const choice = atom({ plugin: 'wt-launcher', key: 'choice' } as const, null as Choice | null)
const base = atom({ plugin: 'wt-launcher', key: 'base' } as const, null as string | null)
const baseOpen = atom({ plugin: 'wt-launcher', key: 'baseOpen' } as const, false)
const notice = atom({ plugin: 'wt-launcher', key: 'notice' } as const, null as string | null)

type Loaded = { choices: BaseChoices; ok: boolean }

// 描画の中では状態を書けないので、モジュールの変数に持つ。bases は Base を押したときに読む
// （読めなかったときは ok: false で残り、次に押したときに読み直す）。
// epoch は帯を出し直すたびに進め、その前に始まった読み込みの結果を捨てるための印
export type Memo = { offered: Offered | null; bases: Loaded | null; loading: Promise<Loaded> | null; epoch: number }

const LABELS = { create: 'Create worktree', continue: 'Continue here' } as const

async function readFlow($: EngineInterface): Promise<Flow> {
  const [isHandled, picked, pickedBase, message] = await Promise.all([read($, handled), read($, choice), read($, base), read($, notice)])
  return { handled: isHandled, choice: picked, base: pickedBase, notice: message }
}

export function registerBand(on: On, options: PluginOptions, memo: Memo): void {
  // 出すかどうかは描画のたびに決め直し、出すと決めたものだけ memo.offered に残す。送信はこの印だけを見る
  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const [flow, isOpen, turns] = await Promise.all([readFlow($), read($, baseOpen), $.session.turns()])
    const facts = { turns, isHandled: flow.handled, hasSurvey: e.props.hasSurvey, root: turns === 0 && !flow.handled ? await inspectRepo($) : null }
    if (!shouldOffer(facts)) {
      memo.offered = null
      memo.bases = null
      memo.loading = null
      memo.epoch++
      return next(e)
    }
    const now = (memo.offered ??= await loadSettings($, options, facts.root))

    const picked = selected(flow, now)
    const baseValue = flow.base ?? memo.bases?.choices.initial ?? now.settings.worktree_base
    const baseLabel = memo.bases?.choices.options.find(option => option.value === baseValue)?.label ?? baseValue
    const { Box, Button, Select, Text } = $.ui.resolve(e)
    return (
      <Box flexDirection="column">
        <Box>
          <Text dimColor>Worktree: </Text>
          <Button
            key="worktree"
            hotkey="w"
            label={`${LABELS[picked]} ▾`}
            onPress={async () => {
              await update($, choice, current => flipped(current, now))
              await update($, notice, () => null)
              await update($, baseOpen, () => false)
            }}
          />
          {picked === 'create' ? (
            <Box>
              <Text dimColor>  Base: </Text>
              <Button
                key="base"
                hotkey="b"
                label={`${baseLabel} ▾`}
                onPress={async () => {
                  // 開いているときは閉じるだけで、読み直さない
                  if (await read($, baseOpen)) {
                    await update($, baseOpen, () => false)
                    return
                  }
                  if (memo.bases === null || !memo.bases.ok) {
                    const epoch = memo.epoch
                    const loading = (memo.loading ??= loadBases($, now.settings.worktree_base))
                    const loaded = await loading
                    // 待っている間に帯が出し直されたなら、古い結果は使わない
                    if (memo.epoch !== epoch) return
                    memo.bases = loaded
                    if (!loaded.ok) memo.loading = null
                  }
                  await update($, baseOpen, () => true)
                  // 一覧にキーを向ける。待たない（描画を待つ呼び出しで押下の処理を止めないため）。向けられなければ Tab で移る
                  void $.ui.focus({ requestId: e.requestId, key: 'base-list' }).catch(() => undefined)
                }}
              />
            </Box>
          ) : null}
        </Box>
        {picked === 'create' && isOpen && memo.bases !== null ? (
          <Select
            key="base-list"
            label="Base"
            options={memo.bases.choices.options}
            value={baseValue}
            autoFocus
            onSelect={async value => {
              await update($, base, () => value)
              await update($, baseOpen, () => false)
            }}
          />
        ) : null}
        {now.warnings.map(warning => (
          <Text key={warning} color="text-warning">{warning}</Text>
        ))}
        {flow.notice === null ? null : <Text color="text-danger">{flow.notice}</Text>}
      </Box>
    )
  })

  // 人が Base の一覧と Base のボタンのどちらでもない所へリングを移したら閉じる。
  // element が無いのはエンジン自身の停止点（ペインの閉じるマークなど）で、一覧ではないので同じく閉じる。
  // プラグインの $.ui.focus（開いた直後の一覧への移動）は人の操作ではないので閉じない
  on('ui.focus', { component: 'AbovePrompt' }, async ($, e, next) => {
    const away = e.origin.kind === 'person' && e.element !== 'base-list' && e.element !== 'base'
    if (away && (await read($, baseOpen))) await update($, baseOpen, () => false)
    return next(e)
  })

  on('ui.render', { component: 'SessionMode' }, async ($, e, next) => {
    const current = memo.offered
    if (current === null || selected(await readFlow($), current) !== 'create') return next(e)
    return next({ ...e, props: { ...e.props, modes: [...e.props.modes, '→ worktree'] } })
  })
}

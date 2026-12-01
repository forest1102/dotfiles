import type { Register } from 'claude-code'

import { divert } from '../infrastructure/divert'
import { registerBand } from './band'
import type { Memo } from './band'

export const register: Register = (on, options) => {
  const memo: Memo = { offered: null, bases: null, loading: null, epoch: 0 }

  // 失敗したら必ず通す（fail open）
  on('prompt.submit', async ($, e, next) => {
    let diverted: { drop: string } | null = null
    try {
      diverted = await divert($, e, memo)
    } catch {
      diverted = null
    }
    return diverted ?? next(e)
  })

  registerBand(on, options, memo)
}

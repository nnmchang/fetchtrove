import { describe, expect, it } from 'vitest'
import type { ViewerSettings, WorkPageRef } from './types'
import { initialView } from './viewerInitial'

const DEFAULTS: ViewerSettings = {
  spreadMode: 'auto',
  railPos: 'side',
  rtl: true,
  coverAlone: false,
  railCollapsed: false,
  lastReadPage: null,
  completedAt: null,
}

function pages(kinds: Array<'image' | 'video'>): WorkPageRef[] {
  return kinds.map((kind, index) => ({ index, name: `${index}.jpg`, url: `/p/${index}`, isWide: false, isVideo: kind === 'video' }))
}

describe('initialView', () => {
  it('keeps the manga defaults for image-only works', () => {
    expect(initialView(pages(['image', 'image']), DEFAULTS, DEFAULTS, false)).toEqual({
      spreadMode: 'auto',
      rtl: true,
      page: 1,
    })
  })

  it('opens video works in single-page left-to-right mode at the first video', () => {
    expect(initialView(pages(['image', 'video']), DEFAULTS, DEFAULTS, false)).toEqual({
      spreadMode: 'single',
      rtl: false,
      page: 2,
    })
  })

  it('respects settings the user has saved for the work', () => {
    const saved: ViewerSettings = { ...DEFAULTS, spreadMode: 'spread', rtl: true, lastReadPage: 1 }
    expect(initialView(pages(['image', 'video']), saved, DEFAULTS, false)).toEqual({
      spreadMode: 'spread',
      rtl: true,
      page: 1,
    })
  })

  it('resumes from the last read page even when the display settings are untouched', () => {
    const resumed: ViewerSettings = { ...DEFAULTS, lastReadPage: 1 }
    expect(initialView(pages(['image', 'video']), resumed, DEFAULTS, false).page).toBe(1)
  })

  it('uses single-page mode on mobile for untouched settings and clamps the page', () => {
    const beyond: ViewerSettings = { ...DEFAULTS, lastReadPage: 99 }
    expect(initialView(pages(['image', 'image', 'image']), beyond, DEFAULTS, true)).toEqual({
      spreadMode: 'single',
      rtl: true,
      page: 3,
    })
  })
})

import { render as mount } from '@testing-library/react'
import type { ReactElement } from 'react'
import { ReferenceContext } from './api'
import { liveSource } from './live'

export function render(view: ReactElement) {
  return mount(view, {
    wrapper: ({ children }) => (
      <ReferenceContext.Provider value={liveSource}>{children}</ReferenceContext.Provider>
    ),
  })
}

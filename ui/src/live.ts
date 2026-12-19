import { ApiError, type ReferenceSource, type Plan } from './api'

async function request<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, { cache: 'no-store', credentials: 'omit', ...init })
  const value = await response.json()
  if (!response.ok) throw new ApiError(response.status, value.error, value.issues)
  return value
}
function endpoint(name: string, generation: number, args: Record<string, string> = {}) {
  return `/api/${name}?${new URLSearchParams({ generation: String(generation), ...args })}`
}

export const liveSource: ReferenceSource = {
  kind: 'live',
  read(name, generation, params, signal) {
    return request(endpoint(name, generation, params), { signal })
  },
  match(generation, target, currentOnly, raw, signal) {
    return request(endpoint('match', generation, { target, currentOnly: String(currentOnly) }), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: raw,
      signal,
    })
  },
  watch(set) {
    let timer: ReturnType<typeof setTimeout>
    let generation: number | undefined
    const controller = new AbortController()
    async function poll() {
      try {
        const init = { signal: controller.signal }
        const status = await request<{ generation: number }>('/api/status', init)
        if (generation !== status.generation) {
          const plan = await request<Plan>('/api/plan', init)
          generation = plan.generation
          if (!controller.signal.aborted) set({ plan })
        }
      } catch (err) {
        generation = undefined
        if (!controller.signal.aborted) {
          set({
            error:
              err instanceof ApiError
                ? err
                : new ApiError(0, 'Connection lost. Waiting for the local server.'),
          })
        }
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(poll, 1200)
      }
    }
    void poll()
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  },
}

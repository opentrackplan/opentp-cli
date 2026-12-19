import { createRoot } from 'react-dom/client'
import App from './App'
import { ReferenceContext } from './api'
import { liveSource } from './live'
import './styles.css'

createRoot(document.getElementById('root')!).render(
  <ReferenceContext.Provider value={liveSource}>
    <App />
  </ReferenceContext.Provider>,
)

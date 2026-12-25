import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { Broken, Guard } from './ui/Guard';
import { setTheme, theme } from './core/theme';
import './style.css';

setTheme(theme());
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Guard instead={<Broken />}>
      <App />
    </Guard>
  </StrictMode>,
);

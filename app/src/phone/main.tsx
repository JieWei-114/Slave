import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../style.css';
import './phone.css';
import { Phone } from './Phone';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Phone />
  </StrictMode>,
);

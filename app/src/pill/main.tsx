import { createRoot } from 'react-dom/client';
import { Pill } from './Pill';
import { setTheme, theme } from '../core/theme';
import '../style.css';
import './pill.css';

setTheme(theme());
createRoot(document.getElementById('root')!).render(<Pill />);

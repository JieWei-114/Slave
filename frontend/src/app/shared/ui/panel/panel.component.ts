/**
 * Panel Component
 * Right-side panel with tabs for Memory, Files, Web Search and Rules
 */
import {
  Component,
  Input,
  Output,
  EventEmitter,
  AfterViewInit,
  ElementRef,
  Inject,
  PLATFORM_ID,
} from '@angular/core';
import { isPlatformBrowser } from '@angular/common';
import { CommonModule } from '@angular/common';
import { MemoryPage } from '../../../features/memory/page/memory.page';
import { FilesPage } from '../../../features/file/page/files.page';
import { WebSearchComponent } from '../../../features/web/page/web-search.component';
import { RulesPanelComponent } from '../../../features/rules/page/rules.page';

type PanelTab = 'memory' | 'files' | 'web' | 'rules';

const MIN_PANEL_WIDTH = 390;
const MAX_PANEL_WIDTH = 600;
/** One key press of the resize separator, in pixels */
const RESIZE_STEP = 20;

@Component({
  selector: 'app-panel',
  standalone: true,
  imports: [CommonModule, MemoryPage, FilesPage, WebSearchComponent, RulesPanelComponent],
  templateUrl: './panel.component.html',
  styleUrls: ['./panel.component.css'],
})
export class PanelComponent implements AfterViewInit {
  @Input() sessionId!: string;
  @Output() close = new EventEmitter<void>();

  readonly tabs: { id: PanelTab; label: string }[] = [
    { id: 'memory', label: 'Memory' },
    { id: 'files', label: 'Files' },
    { id: 'web', label: 'Web' },
    { id: 'rules', label: 'Rules' },
  ];

  activeTab: PanelTab = 'memory';
  private isResizing = false;
  private startX = 0;
  private startWidth = 0;

  constructor(
    private elementRef: ElementRef,
    @Inject(PLATFORM_ID) private platformId: object,
  ) {}

  ngAfterViewInit(): void {
    if (isPlatformBrowser(this.platformId)) {
      this.restorePanelWidth();
      this.setupPanelResize();
    }
  }

  /**
   * Restore the last user-dragged width so the panel opens at a stable size
   */
  private restorePanelWidth(): void {
    const saved = Number(localStorage.getItem('panel-width'));
    if (saved >= MIN_PANEL_WIDTH && saved <= MAX_PANEL_WIDTH) {
      const panel = this.elementRef.nativeElement;
      panel.style.width = saved + 'px';
    }
  }

  /**
   * Setup mouse event handlers for panel resizing
   * Allows user to drag the left edge to resize panel width
   */
  private setupPanelResize(): void {
    // Start resize on handle mousedown
    document.addEventListener('mousedown', (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      if (!target.classList.contains('panel-resize-handle')) return;

      e.preventDefault();
      this.isResizing = true;
      this.startX = e.clientX;

      const panel = this.elementRef.nativeElement;
      if (!panel) return;

      this.startWidth = panel.offsetWidth;
      document.body.style.cursor = 'ew-resize';
      document.body.style.userSelect = 'none';
    });

    // Update width during drag
    document.addEventListener('mousemove', (e: MouseEvent) => {
      if (!this.isResizing) return;

      e.preventDefault();
      const panel = this.elementRef.nativeElement;
      if (!panel) return;

      // Drag left increases width (panel on right side)
      const delta = this.startX - e.clientX;
      const newWidth = this.startWidth + delta;

      // Enforce min/max width constraints
      if (newWidth >= MIN_PANEL_WIDTH && newWidth <= MAX_PANEL_WIDTH) {
        panel.style.width = newWidth + 'px';
      }
    });

    // End resize on mouseup
    document.addEventListener('mouseup', () => {
      if (this.isResizing) {
        this.isResizing = false;
        document.body.style.cursor = '';
        document.body.style.userSelect = '';
        const width = this.elementRef.nativeElement?.offsetWidth;
        if (width) localStorage.setItem('panel-width', String(width));
      }
    });
  }

  /**
   * Arrow-key resize, so the width is reachable without a pointer drag.
   */
  onResizeKeydown(event: KeyboardEvent): void {
    const direction = event.key === 'ArrowLeft' ? 1 : event.key === 'ArrowRight' ? -1 : 0;
    if (!direction) return;

    event.preventDefault();
    const panel = this.elementRef.nativeElement;
    if (!panel) return;

    const next = panel.offsetWidth + direction * RESIZE_STEP;
    const clamped = Math.min(MAX_PANEL_WIDTH, Math.max(MIN_PANEL_WIDTH, next));
    panel.style.width = clamped + 'px';
    if (isPlatformBrowser(this.platformId)) {
      localStorage.setItem('panel-width', String(clamped));
    }
  }

  /**
   * Roving-tabindex arrow navigation across the tab strip. Selection follows
   * focus, which is the expected behaviour when switching a tab is cheap.
   */
  onTabsKeydown(event: KeyboardEvent): void {
    const current = this.tabs.findIndex((t) => t.id === this.activeTab);
    let next = -1;

    switch (event.key) {
      case 'ArrowRight':
        next = (current + 1) % this.tabs.length;
        break;
      case 'ArrowLeft':
        next = (current - 1 + this.tabs.length) % this.tabs.length;
        break;
      case 'Home':
        next = 0;
        break;
      case 'End':
        next = this.tabs.length - 1;
        break;
      default:
        return;
    }

    event.preventDefault();
    this.selectTab(this.tabs[next].id);
    this.focusTab(this.tabs[next].id);
  }

  private focusTab(tab: PanelTab): void {
    const el = this.elementRef.nativeElement?.querySelector(
      `#panel-tab-${tab}`,
    ) as HTMLElement | null;
    el?.focus();
  }

  /**
   * Switch active tab
   */
  selectTab(tab: PanelTab): void {
    this.activeTab = tab;
  }

  /**
   * Emit close event to parent
   */
  onClose(): void {
    this.close.emit();
  }
}

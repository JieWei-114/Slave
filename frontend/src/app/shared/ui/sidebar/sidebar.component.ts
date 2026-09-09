import { Component, ElementRef, EventEmitter, Input, Output, HostListener } from '@angular/core';
import { CommonModule } from '@angular/common';
import { FormsModule } from '@angular/forms';
import { RouterLink, RouterLinkActive } from '@angular/router';
import { ChatSession } from '../../../features/chat/services/chat.model';
import { DragDropModule, CdkDragDrop, moveItemInArray } from '@angular/cdk/drag-drop';

@Component({
  selector: 'app-sidebar',
  standalone: true,
  imports: [CommonModule, FormsModule, DragDropModule, RouterLink, RouterLinkActive],
  templateUrl: './sidebar.component.html',
  styleUrls: ['./sidebar.component.css'],
})
export class SidebarComponent {
  @Input({ required: true }) sessions!: ChatSession[];
  @Input({ required: true }) activeId!: string | null;
  @Input() collapsed = false;
  @Input() showTools = false;

  @Output() toggleTools = new EventEmitter<void>();
  @Output() toggleSidebar = new EventEmitter<void>();

  @Output() newSession = new EventEmitter<void>();
  @Output() selectSession = new EventEmitter<string>();
  @Output() deleteSession = new EventEmitter<string>();
  @Output() renameSession = new EventEmitter<{ id: string; title: string }>();

  @Output() sessionsReordered = new EventEmitter<ChatSession[]>();

  editingId: string | null = null;
  menuOpenId: string | null = null;
  draftTitle = '';

  /** Two-click delete confirmation: id of the session pending confirmation */
  confirmingDeleteId: string | null = null;
  private confirmTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(private elementRef: ElementRef<HTMLElement>) {}

  requestDelete(id: string, event: Event): void {
    event.stopPropagation();
    if (this.confirmingDeleteId === id) {
      if (this.confirmTimer) clearTimeout(this.confirmTimer);
      this.confirmingDeleteId = null;
      this.menuOpenId = null;
      this.deleteSession.emit(id);
      return;
    }
    this.confirmingDeleteId = id;
    if (this.confirmTimer) clearTimeout(this.confirmTimer);
    // Auto-reset the confirmation after a few seconds
    this.confirmTimer = setTimeout(() => (this.confirmingDeleteId = null), 3000);
  }

  startEdit(session: ChatSession): void {
    this.editingId = session.id;
    this.draftTitle = session.title;
    this.menuOpenId = null;
  }

  commitEdit(): void {
    if (!this.editingId) return;

    this.renameSession.emit({
      id: this.editingId,
      title: this.draftTitle.trim() || 'New chat',
    });
    this.editingId = null;
  }

  /** Leave the field without emitting a rename */
  cancelEdit(): void {
    this.editingId = null;
    this.draftTitle = '';
  }

  onDrop(event: CdkDragDrop<ChatSession[]>) {
    moveItemInArray(this.sessions, event.previousIndex, event.currentIndex);
    this.sessionsReordered.emit(this.sessions);
  }

  @HostListener('document:click', ['$event'])
  onDocumentClick(event: MouseEvent) {
    const target = event.target as HTMLElement;
    const isClickInside = target.closest('.menu-container');

    if (!isClickInside) {
      this.menuOpenId = null;
    }
  }

  @HostListener('document:keydown.escape')
  onEscape() {
    if (this.menuOpenId) {
      const id = this.menuOpenId;
      this.menuOpenId = null;
      this.focusMenuTrigger(id);
    }
  }

  toggleMenu(id: string, event: Event) {
    event.stopPropagation();
    this.menuOpenId = this.menuOpenId === id ? null : id;
  }

  /** Down arrow opens the row menu and lands on its first item */
  onMenuTriggerKeydown(id: string, event: KeyboardEvent) {
    if (event.key !== 'ArrowDown') return;
    event.preventDefault();
    event.stopPropagation();
    this.menuOpenId = id;
    setTimeout(() => this.focusMenuItem(id, 0));
  }

  /** Roving focus within an open row menu */
  onMenuKeydown(id: string, event: KeyboardEvent) {
    const items = this.menuItems(id);
    if (!items.length) return;

    const current = items.indexOf(document.activeElement as HTMLElement);

    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        this.focusMenuItem(id, (current + 1) % items.length);
        break;
      case 'ArrowUp':
        event.preventDefault();
        this.focusMenuItem(id, (current - 1 + items.length) % items.length);
        break;
      case 'Home':
        event.preventDefault();
        this.focusMenuItem(id, 0);
        break;
      case 'End':
        event.preventDefault();
        this.focusMenuItem(id, items.length - 1);
        break;
      case 'Tab':
        this.menuOpenId = null;
        break;
    }
  }

  private menuItems(id: string): HTMLElement[] {
    const menu = this.elementRef.nativeElement.querySelector(
      `[id="session-menu-${id}"]`,
    ) as HTMLElement | null;
    return menu ? Array.from(menu.querySelectorAll<HTMLElement>('[role="menuitem"]')) : [];
  }

  private focusMenuItem(id: string, index: number): void {
    this.menuItems(id)[index]?.focus();
  }

  private focusMenuTrigger(id: string): void {
    const menu = this.elementRef.nativeElement.querySelector(
      `[aria-controls="session-menu-${id}"]`,
    ) as HTMLElement | null;
    menu?.focus();
  }
}

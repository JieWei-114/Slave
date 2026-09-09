import {
  Component,
  ElementRef,
  EventEmitter,
  HostListener,
  Inject,
  Input,
  OnChanges,
  Output,
  PLATFORM_ID,
  SimpleChanges,
  ViewChild,
} from '@angular/core';
import { CommonModule, isPlatformBrowser } from '@angular/common';

@Component({
  selector: 'app-error-boundary',
  standalone: true,
  imports: [CommonModule],
  templateUrl: './error-boundary.component.html',
  styleUrls: ['./error-boundary.component.css'],
})
export class ErrorBoundaryComponent implements OnChanges {
  @Input() error: string | null = null;
  @Input() showRetry = true;
  @Output() retry = new EventEmitter<void>();
  @Output() close = new EventEmitter<void>();

  @ViewChild('dialog') dialog?: ElementRef<HTMLElement>;

  /** Element that had focus when the dialog opened, so it can be handed back */
  private previouslyFocused: HTMLElement | null = null;

  constructor(@Inject(PLATFORM_ID) private platformId: object) {}

  ngOnChanges(changes: SimpleChanges): void {
    if (!changes['error'] || !isPlatformBrowser(this.platformId)) return;

    const opened = !!this.error && !changes['error'].previousValue;
    const closed = !this.error && !!changes['error'].previousValue;

    if (opened) {
      this.previouslyFocused = document.activeElement as HTMLElement | null;
      // The dialog node only exists after the *ngIf renders it.
      setTimeout(() => this.focusFirst());
    } else if (closed) {
      this.restoreFocus();
    }
  }

  @HostListener('document:keydown.escape')
  onEscape(): void {
    if (this.error) {
      this.restoreFocus();
      this.close.emit();
    }
  }

  onDismiss(): void {
    this.restoreFocus();
    this.close.emit();
  }

  onRetry(): void {
    this.restoreFocus();
    this.retry.emit();
  }

  /**
   * Tab cycles inside the dialog. A modal that leaks focus to the page behind
   * its scrim leaves a keyboard user navigating something they cannot see.
   */
  onKeydown(event: KeyboardEvent): void {
    if (event.key !== 'Tab') return;

    const items = this.focusable();
    if (!items.length) return;

    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement as HTMLElement | null;

    if (event.shiftKey && (active === first || !this.dialog?.nativeElement.contains(active))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  private focusable(): HTMLElement[] {
    const root = this.dialog?.nativeElement;
    if (!root) return [];
    return Array.from(
      root.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), select, textarea, [tabindex]:not([tabindex="-1"])',
      ),
    ).filter((el) => el.offsetParent !== null || el === root);
  }

  private focusFirst(): void {
    const items = this.focusable();
    (items[0] ?? this.dialog?.nativeElement)?.focus();
  }

  private restoreFocus(): void {
    if (!isPlatformBrowser(this.platformId)) return;
    const target = this.previouslyFocused;
    this.previouslyFocused = null;
    if (target && document.contains(target)) {
      target.focus();
    }
  }
}

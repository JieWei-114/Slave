import {
  Component,
  Input,
  Output,
  EventEmitter,
  OnChanges,
  OnDestroy,
  AfterViewChecked,
  SimpleChanges,
  ViewChild,
  ElementRef,
} from '@angular/core';
import { CommonModule } from '@angular/common';
import { FormsModule } from '@angular/forms';

import { ChatMessage } from '../../../features/chat/services/chat.model';
import { ChatStore } from '../../../features/chat/store/chat.store';
import { VoiceApi } from '../../../features/chat/services/voice.api';
import { VoicePlaybackService } from '../../../features/chat/services/voice-playback.service';
import { AutoResizeTextareaDirective } from '../../directives/auto-resize-textarea.directive';
import { ContextIndicatorComponent } from '../context-indicator/context-indicator.component';
import { MarkdownPipe } from '../../pipes/markdown.pipe';

@Component({
  selector: 'app-chat-message-bubble',
  standalone: true,
  imports: [
    CommonModule,
    FormsModule,
    AutoResizeTextareaDirective,
    ContextIndicatorComponent,
    MarkdownPipe,
  ],
  templateUrl: './chat-message-buble.component.html',
  styleUrls: ['./chat-message-buble.component.css'],
})
export class ChatMessageBubbleComponent implements OnChanges, AfterViewChecked, OnDestroy {
  @Input() message!: ChatMessage;
  @Input() isLastUserMessage = false;
  /** True while this message is the one currently receiving streamed tokens */
  @Input() isStreaming = false;

  @Output() editAndResend = new EventEmitter<{
    content: string;
    attachment?: { filename: string; content: string };
  }>();

  @ViewChild('mainContent') private mainContentRef?: ElementRef<HTMLElement>;

  /** Per-instance suffix so aria-controls points at this bubble's own panel */
  private static instanceCounter = 0;
  private readonly instanceId = ++ChatMessageBubbleComponent.instanceCounter;

  /**
   * UI State
   */
  isEditing = false;
  editedContent = '';
  showReasoning = false;
  showMetadata = false;
  manuallyToggled = false; // Track if user manually toggled reasoning
  private previousReasoningLength = 0;
  private messageKey = '';
  private copyResetTimers = new Set<ReturnType<typeof setTimeout>>();

  /** Confidence band cut-offs, matching the thresholds used across the app */
  private static readonly CONFIDENCE_HIGH = 0.8;
  private static readonly CONFIDENCE_MODERATE = 0.6;

  /** How long a code-block button shows its result before reverting to "Copy" */
  private static readonly COPY_FEEDBACK_MS = 1500;

  constructor(
    private store: ChatStore,
    private voiceApi: VoiceApi,
    private voicePlayback: VoicePlaybackService,
  ) {}

  ngOnChanges(changes: SimpleChanges): void {
    if (!changes['message']) return;

    const nextKey = this.message ? `${this.message.role}|${this.message.created_at}` : '';

    if (nextKey && nextKey !== this.messageKey) {
      // Reset per-message UI state when a different message is bound.
      this.showReasoning = false;
      this.manuallyToggled = false;
      this.showMetadata = false;
      this.previousReasoningLength = 0;
      this.messageKey = nextKey;
    }

    if (this.manuallyToggled) return;

    const currentReasoning = this.message?.meta?.reasoning || '';
    const currentLength = currentReasoning.length;

    // Auto-open only while reasoning is actively streaming and text is growing.
    if (
      this.message?.meta?.reasoning_streaming &&
      currentLength > this.previousReasoningLength &&
      currentLength > 0
    ) {
      this.showReasoning = true;
    }

    this.previousReasoningLength = currentLength;
  }

  ngAfterViewChecked(): void {
    this.addCodeCopyControls();
  }

  ngOnDestroy(): void {
    this.clearSpeakHintTimer();
    this.copyResetTimers.forEach((timer) => clearTimeout(timer));
    this.copyResetTimers.clear();
  }

  /**
   * Live status
   */

  get reasoningPanelId(): string {
    return `reasoning-panel-${this.instanceId}`;
  }

  get isReasoningStreaming(): boolean {
    return !!this.message?.meta?.reasoning_streaming;
  }

  /** The panel is meaningless with no reasoning to show, so it stays unrendered */
  get hasReasoningPanel(): boolean {
    return !!(this.message?.meta?.reasoning || this.isReasoningStreaming);
  }

  /**
   * What the model is doing right now, drawn from the store's verification
   * status so the phases the backend reports (reasoning, answering, verifying)
   * are visible at the bubble instead of only in the header.
   */
  get streamStatusText(): string {
    if (this.isReasoningStreaming) return 'Thinking through the answer…';

    const status = this.store.verificationStatus();
    if (status.type === 'verifying') return status.message || 'Verifying answer…';
    if (status.type === 'verified') {
      return status.message ? `Checked — ${status.message}` : 'Checked';
    }

    return this.message?.content ? 'Writing response…' : 'Thinking…';
  }

  /**
   * Confidence, as words
   */

  private get finalConfidence(): number | null {
    const value = this.message?.meta?.confidence_final;
    return typeof value === 'number' ? value : null;
  }

  get confidenceBand(): 'high' | 'moderate' | 'low' | null {
    const value = this.finalConfidence;
    if (value === null) return null;
    if (value >= ChatMessageBubbleComponent.CONFIDENCE_HIGH) return 'high';
    if (value >= ChatMessageBubbleComponent.CONFIDENCE_MODERATE) return 'moderate';
    return 'low';
  }

  get confidenceBandLabel(): string {
    switch (this.confidenceBand) {
      case 'high':
        return 'High confidence';
      case 'moderate':
        return 'Moderate confidence';
      case 'low':
        return 'Low confidence';
      default:
        return '';
    }
  }

  get confidencePercent(): string {
    const value = this.finalConfidence;
    return value === null ? '' : (value * 100).toFixed(0);
  }

  /** The single most useful reason the confidence landed where it did */
  get confidenceNote(): string {
    const count = this.unverifiedCount;
    if (count > 0) return `${count} ${count === 1 ? 'claim' : 'claims'} unverified`;
    if (this.conflictCount > 0) {
      return `${this.conflictCount} source ${this.conflictCount === 1 ? 'conflict' : 'conflicts'}`;
    }
    if (this.vetoLevel) return `reasoning veto: ${this.vetoLevel}`;
    if (this.confidenceCapped) return 'capped by verification';
    return '';
  }

  /**
   * Unverified-claim warning
   */

  private get riskLevel(): string {
    const risk = (this.message?.meta?.factual_guard?.risk || '').toLowerCase();
    return risk === 'none' ? '' : risk;
  }

  get unverifiedCount(): number {
    return this.message?.meta?.factual_guard?.unverified_entities?.length ?? 0;
  }

  get conflictCount(): number {
    return this.message?.meta?.source_conflicts?.length ?? 0;
  }

  private get vetoLevel(): string {
    const level = (this.message?.meta?.reasoning_veto?.level || '').toLowerCase();
    return level === 'none' ? '' : level;
  }

  /** A cap below 1 means verification actively held the confidence down */
  private get confidenceCapped(): boolean {
    const guardCap = this.message?.meta?.factual_guard?.cap;
    const vetoCap = this.message?.meta?.reasoning_veto?.confidence_cap;
    return (typeof guardCap === 'number' && guardCap < 1) ||
      (typeof vetoCap === 'number' && vetoCap < 1);
  }

  get hasGuardWarning(): boolean {
    return (
      !!this.riskLevel ||
      this.unverifiedCount > 0 ||
      this.conflictCount > 0 ||
      !!this.vetoLevel ||
      this.confidenceCapped
    );
  }

  get hasTrustRow(): boolean {
    return !!this.confidenceBand || this.hasGuardWarning;
  }

  /** Words, not a symbol: the count is the thing the reader needs */
  get guardBadgeLabel(): string {
    const count = this.unverifiedCount;
    if (count > 0) return `${count} ${count === 1 ? 'claim' : 'claims'} unverified`;
    if (this.conflictCount > 0) {
      return `${this.conflictCount} source ${this.conflictCount === 1 ? 'conflict' : 'conflicts'}`;
    }
    if (this.riskLevel === 'high') return 'High factual risk';
    if (this.riskLevel) return 'Unverified content';
    if (this.vetoLevel) return 'Reasoning flagged';
    return 'Confidence capped';
  }

  get guardBadgeTitle(): string {
    return `${this.guardBadgeLabel} — open the context panel for details`;
  }

  get guardSeverity(): 'high' | 'medium' | 'low' {
    if (this.riskLevel === 'high' || this.vetoLevel === 'hard') return 'high';
    if (this.riskLevel === 'med' || this.conflictCount > 0 || this.unverifiedCount > 0) {
      return 'medium';
    }
    return 'low';
  }

  /**
   * Code-block copy control
   *
   * Rendered markdown arrives as innerHTML, so the control is attached to each
   * <pre> after render rather than declared in the template. Re-attaching is
   * idempotent, which matters because streaming replaces the markup on every
   * token.
   */
  private addCodeCopyControls(): void {
    const root = this.mainContentRef?.nativeElement;
    if (!root || typeof document === 'undefined') return;

    root.querySelectorAll('pre').forEach((pre) => {
      if (pre.querySelector('.code-copy')) return;

      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'code-copy';
      button.textContent = 'Copy';
      button.setAttribute('aria-label', 'Copy code to clipboard');
      button.addEventListener('click', (event) => {
        event.stopPropagation();
        void this.copyCodeBlock(pre, button);
      });
      // First child so the float reserves space rather than overlapping code
      pre.insertBefore(button, pre.firstChild);
    });
  }

  private async copyCodeBlock(pre: HTMLElement, button: HTMLButtonElement): Promise<void> {
    const code = pre.querySelector('code');
    let text = code?.textContent ?? '';
    if (!code) {
      // No <code> wrapper: take the <pre> text minus the control we injected
      const clone = pre.cloneNode(true) as HTMLElement;
      clone.querySelectorAll('.code-copy').forEach((el) => el.remove());
      text = clone.textContent ?? '';
    }

    const copied = await this.writeToClipboard(text.replace(/\n+$/, ''));
    button.textContent = copied ? 'Copied' : 'Press Ctrl+C';

    const timer = setTimeout(() => {
      button.textContent = 'Copy';
      this.copyResetTimers.delete(timer);
    }, ChatMessageBubbleComponent.COPY_FEEDBACK_MS);
    this.copyResetTimers.add(timer);
  }

  private async writeToClipboard(text: string): Promise<boolean> {
    if (!text) return false;
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Clipboard API is unavailable over plain HTTP and in some sandboxes
      return false;
    }
  }

  /**
   * UI Actions
   */
  toggleReasoning(): void {
    this.showReasoning = !this.showReasoning;
    this.manuallyToggled = true; // Mark as manually toggled to prevent auto-opening
  }

  toggleMetadata(): void {
    this.showMetadata = !this.showMetadata;
  }

  remember(): void {
    if (!this.message || this.message.remembered) return;

    this.store.rememberMessage(this.message);
  }

  startEdit(): void {
    this.isEditing = true;
    this.editedContent = this.message.content ?? '';
  }

  cancelEdit(): void {
    this.isEditing = false;
    this.editedContent = '';
  }

  saveAndResend(): void {
    const trimmed = this.editedContent.trim();
    if (!trimmed) return;

    this.isEditing = false;
    this.editAndResend.emit({
      content: trimmed,
      attachment: this.message.attachment,
    });
  }

  onEnterKey(event: Event): void {
    const keyboardEvent = event as KeyboardEvent;

    if (keyboardEvent.ctrlKey) {
      keyboardEvent.preventDefault();
      this.saveAndResend();
    }
  }

  /**
   *  Template Helpers
   */
  get isUser(): boolean {
    return this.message?.role === 'user';
  }

  get isAssistant(): boolean {
    return this.message?.role === 'assistant';
  }

  get isReasoningEnabled(): boolean {
    return this.store.reasoningEnabled();
  }

  /**
   * Voice output (text-to-speech)
   */
  private get voiceKey(): string {
    return `${this.message?.role}|${this.message?.created_at}`;
  }

  get canSpeak(): boolean {
    return (
      this.isAssistant &&
      this.voiceApi.ttsEnabled() &&
      !!this.message?.content &&
      !this.store.loading() // hide while the response is still streaming
    );
  }

  get isSpeaking(): boolean {
    return this.voicePlayback.playingKey() === this.voiceKey;
  }

  get isSpeakLoading(): boolean {
    return this.voicePlayback.loadingKey() === this.voiceKey;
  }

  /** True while a slow first-time speak is likely downloading the voice model */
  isSpeakDownloadHint = false;
  private speakHintTimer: ReturnType<typeof setTimeout> | null = null;

  get speakTitle(): string {
    if (this.isSpeakLoading && this.isSpeakDownloadHint) {
      // "Downloading" only when the model truly isn't cached yet;
      // otherwise it's just slow synthesis on CPU.
      return this.voiceApi.ttsReady() ? 'Generating speech…' : 'Downloading voice model…';
    }
    if (this.isSpeaking) return 'Stop playback';
    if (!this.voiceApi.ttsReady()) return 'First use will download the voice model (~30s)';
    return 'Read message aloud';
  }

  toggleSpeak(): void {
    if (!this.message?.content) return;

    // Flip a hint after 3s: a long first fetch means the model is downloading
    this.clearSpeakHintTimer();
    this.speakHintTimer = setTimeout(() => {
      this.isSpeakDownloadHint = true;
    }, 3000);

    void this.voicePlayback.toggle(this.voiceKey, this.message.content).finally(() => {
      this.clearSpeakHintTimer();
      this.isSpeakDownloadHint = false;
    });
  }

  private clearSpeakHintTimer(): void {
    if (this.speakHintTimer) {
      clearTimeout(this.speakHintTimer);
      this.speakHintTimer = null;
    }
  }
}

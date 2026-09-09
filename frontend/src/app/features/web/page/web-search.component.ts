import { Component, OnInit, OnDestroy, ChangeDetectionStrategy, effect } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { CommonModule } from '@angular/common';
import { ChatStore } from '../../chat/store/chat.store';
import { WebApi } from '../service/web.api';
import { QuotaInfo, WebSearchResult } from '../service/web.model';
import { AppButtonComponent } from '../../../shared/ui/button/app-button.component';
import { ErrorBannerComponent } from '../../../shared/ui/banner/error-banner.component';
import { WebStore } from '../store/web.store';
import { Subject } from 'rxjs';
import { takeUntil } from 'rxjs/operators';
import { signal } from '@angular/core';

@Component({
  selector: 'app-web-search',
  standalone: true,
  imports: [FormsModule, CommonModule, AppButtonComponent, ErrorBannerComponent],
  templateUrl: './web-search.component.html',
  styleUrls: ['./web-search.component.css'],
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class WebSearchComponent implements OnInit, OnDestroy {
  q = signal('');
  results = signal<WebSearchResult[]>([]);
  quotas = signal<QuotaInfo | null>(null);
  loading = signal(false);
  error = signal('');

  /**
   * The query the displayed results belong to. Empty means no search has run,
   * which is what separates "nothing found" from "nothing asked".
   */
  searchedQuery = signal('');

  /** Placeholder rows drawn while a search is in flight */
  readonly skeletonRows = [0, 1, 2];

  private destroy$ = new Subject<void>();

  constructor(
    private api: WebApi,
    private chatStore: ChatStore,
    private webStore: WebStore,
  ) {
    // Watch for session changes and update web search results
    effect(() => {
      const sessionId = this.chatStore.currentSessionId();
      if (sessionId) {
        const state = this.webStore.getState();
        this.q.set(state.q);
        this.results.set(state.results);
        this.quotas.set(state.quotas);
        this.loading.set(state.loading);
        this.searchedQuery.set(state.results.length ? state.q : '');
        this.error.set('');
      }
    });
  }

  ngOnInit(): void {
    // Initialize from store for current session
    const state = this.webStore.getState();
    this.q.set(state.q);
    this.results.set(state.results);
    this.quotas.set(state.quotas);
    this.loading.set(state.loading);
    this.searchedQuery.set(state.results.length ? state.q : '');

    this.loadQuotas();
  }

  ngOnDestroy(): void {
    this.destroy$.next();
    this.destroy$.complete();
  }

  loadQuotas(): void {
    this.api
      .getQuotas()
      .pipe(takeUntil(this.destroy$))
      .subscribe({
        next: (quotas) => {
          this.quotas.set(quotas);
          this.webStore.setQuotas(quotas);
        },
        error: () => {
          this.quotas.set(null);
          this.webStore.setQuotas(null);
        },
      });
  }

  search() {
    const query = this.q();
    if (!query.trim()) return;

    this.loading.set(true);
    this.error.set('');
    this.webStore.setLoading(true);
    this.webStore.setQuery(query);

    const sessionId = this.chatStore.currentSessionId();

    this.api
      .webSearch(query, sessionId)
      .pipe(takeUntil(this.destroy$))
      .subscribe({
        next: (res) => {
          const newResults = res.results ?? [];
          const newQuotas = res.quotas ?? null;

          this.results.set(newResults);
          this.quotas.set(newQuotas);
          this.loading.set(false);
          this.searchedQuery.set(query.trim());

          this.webStore.setResults(newResults);
          this.webStore.setQuotas(newQuotas);
          this.webStore.setLoading(false);
        },
        error: () => {
          this.loading.set(false);
          this.webStore.setLoading(false);
          this.error.set('Web search failed. Check your providers in Rules & Settings, then try again.');
        },
      });
  }

  insert(r: any) {
    this.chatStore.appendToDraft(`Web result:\n${r.title}\n${r.snippet}\n${r.link}`);
  }
}

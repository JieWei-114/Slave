/**
 * Files Panel
 * Manage file attachments per session
 */
import { Component, Input, effect, signal } from '@angular/core';
import { CommonModule } from '@angular/common';
import { FormsModule } from '@angular/forms';

import { FilesStore } from '../store/files.store';
import { FilesApi } from '../service/files.api';
import { AppConfigService } from '../../../core/services/app-config.services';
import { AppButtonComponent } from '../../../shared/ui/button/app-button.component';
import { ErrorBannerComponent } from '../../../shared/ui/banner/error-banner.component';

@Component({
  selector: 'app-files-panel',
  standalone: true,
  imports: [CommonModule, FormsModule, AppButtonComponent, ErrorBannerComponent],
  templateUrl: './files.page.html',
  styleUrls: ['./files.page.css'],
})
export class FilesPage {
  private _sessionId = signal<string | null>(null);
  selectedFileName = signal('');
  fileError = signal('');

  /** Name of the file currently in flight, shown alongside the progress bar */
  uploadingFileName = signal('');

  /** Two-click removal confirmation: id of the file pending confirmation */
  confirmingDeleteId: string | null = null;
  private confirmTimer: ReturnType<typeof setTimeout> | null = null;

  @Input({ required: true })
  set sessionId(value: string) {
    this._sessionId.set(value);
  }

  constructor(
    public fileStore: FilesStore,
    private api: FilesApi,
    private config: AppConfigService,
  ) {
    effect(() => {
      const id = this._sessionId();
      if (!id) return;
      this.fileStore.load(id);
    });
  }

  onFileSelected(event: Event): void {
    this.fileError.set('');
    const input = event.target as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;

    const maxBytes = this.config.fileUploadMaxBytes;
    if (file.size > maxBytes) {
      this.fileError.set('File too large.');
      input.value = '';
      return;
    }

    const isBinary = this.config.binaryExtensions.some((ext) =>
      file.name.toLowerCase().endsWith(ext),
    );

    const sessionId = this._sessionId();
    if (!sessionId) return;

    this.uploadingFileName.set(file.name);

    if (isBinary) {
      this.fileStore.uploading.set(true);
      this.api.uploadFile(file).subscribe({
        next: (res) => {
          this.api
            .attachFile(sessionId, { filename: res.filename, content: res.content })
            .subscribe({
              next: () => {
                this.fileStore.uploading.set(false);
                this.selectedFileName.set(res.filename);
                this.fileStore.refresh();
              },
              error: () => {
                this.fileStore.uploading.set(false);
                this.fileError.set('Failed to attach file.');
              },
            });
        },
        error: () => {
          this.fileStore.uploading.set(false);
          this.fileError.set('Failed to extract file content.');
        },
      });
      input.value = '';
      return;
    }

    const reader = new FileReader();
    this.fileStore.uploading.set(true);

    reader.onload = () => {
      const content = String(reader.result ?? '').trim();
      if (!content) {
        this.fileStore.uploading.set(false);
        this.fileError.set('File is empty or unreadable.');
        input.value = '';
        return;
      }

      this.api.attachFile(sessionId, { filename: file.name, content }).subscribe({
        next: () => {
          this.fileStore.uploading.set(false);
          this.selectedFileName.set(file.name);
          this.fileStore.refresh();
        },
        error: () => {
          this.fileStore.uploading.set(false);
          this.fileError.set('Failed to attach file.');
        },
      });
      input.value = '';
    };

    reader.onerror = () => {
      this.fileStore.uploading.set(false);
      this.fileError.set('Failed to read file.');
      input.value = '';
    };

    reader.readAsText(file);
  }

  /** First click arms, second click removes, matching the app's delete pattern */
  requestDelete(fileId: string): void {
    if (this.confirmTimer) clearTimeout(this.confirmTimer);

    if (this.confirmingDeleteId === fileId) {
      this.confirmingDeleteId = null;
      this.deleteFile(fileId);
      return;
    }

    this.confirmingDeleteId = fileId;
    this.confirmTimer = setTimeout(() => (this.confirmingDeleteId = null), 3000);
  }

  deleteFile(fileId: string): void {
    const sessionId = this._sessionId();
    if (!sessionId) return;
    this.fileStore.delete(sessionId, fileId);
  }
}

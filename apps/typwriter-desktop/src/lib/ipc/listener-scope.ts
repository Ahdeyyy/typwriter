import type { ResultAsync } from 'neverthrow';
import type { UnlistenFn } from './events';

/** Own registrations as well as registered listeners. Native registration can
 * finish after its component has unmounted, so returning cleanup alone is not
 * enough: callbacks and late registration results also need lifetime checks. */
export class ListenerScope {
    private active = true;
    private listeners = new Set<UnlistenFn>();

    get destroyed(): boolean {
        return !this.active;
    }

    listen<Args extends unknown[]>(
        subscribe: (handler: (...args: Args) => void) => ResultAsync<UnlistenFn, string>,
        handler: (...args: Args) => void,
        onError: (error: string) => void,
    ): void {
        if (!this.active) return;
        void subscribe((...args) => {
            if (this.active) handler(...args);
        }).match((unlisten) => {
            if (this.active) this.listeners.add(unlisten);
            else unlisten();
        }, onError);
    }

    destroy(): void {
        this.active = false;
        for (const unlisten of this.listeners) unlisten();
        this.listeners.clear();
    }
}

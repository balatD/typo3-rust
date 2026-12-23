// Added by `typo3-rust dev`: reloads the page when the site changed and shows its messages.
{
    const id = new URL(document.currentScript.src).searchParams.get('id');
    const watch = async () => {
        let version = '';
        const bar = document.createElement('div');
        Object.assign(bar.style, {
            position: 'fixed', inset: 'auto 0 0 0', zIndex: '2147483647', padding: '8px 16px',
            background: '#8b1a1a', color: '#fff', font: '14px/1.4 sans-serif',
        });
        for (;;) {
            try {
                const response = await fetch('/_typo3-rust/state?' + version, {cache: 'no-store'});
                const state = await response.json();
                if (state.id !== id) {
                    location.reload();
                    return;
                }
                version = state.version;
                bar.textContent = state.message;
                state.message ? document.body.append(bar) : bar.remove();
            } catch {
                // The server restarts
                await new Promise(resolve => setTimeout(resolve, 200));
            }
        }
    };
    if (window.top === window) {
        watch();
    }
}

// What the renderer's modules use of react-dom. React draws no portal outside a
// browser: what one holds is drawn where it stands.

export const createPortal = children => children;
export const flushSync = act => act();

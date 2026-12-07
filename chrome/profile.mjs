const PROFILES = new Map([
    ['https://mail.google.com', 'email'],
    ['https://outlook.office.com', 'email'],
    ['https://outlook.live.com', 'email'],
    ['https://app.slack.com', 'chat'],
    ['https://discord.com', 'chat'],
    ['https://teams.microsoft.com', 'chat'],
    ['https://teams.live.com', 'chat'],
    ['https://chatgpt.com', 'literal'],
    ['https://claude.ai', 'literal'],
]);

export function profileForUrl(address) {
    try {
        const url = new URL(address);
        return PROFILES.get(url.origin) ?? 'clean';
    } catch {
        return 'clean';
    }
}

export function contextForTab(tab, previous, navigation) {
    const tabId = tab?.id ?? null;
    const profile = profileForUrl(tab?.url);
    const sameDestination = tabId === previous?.tabId && profile === previous.profile &&
        (!navigation || navigation !== tabId);
    return {tabId, profile, token: sameDestination ? previous.token : crypto.randomUUID()};
}

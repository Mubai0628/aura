// Also catches a feature-only dependency introduced through a networking option.
const networking =
  /(?:^|[-_:/])(?:network|net|http[23]?|tls|socket[s]?|tcp|udp|hyper|h2|reqwest|ureq|rustls|tokio|quinn|mio|curl|openssl|schannel|winhttp|winsock|socket2|websocket|hf-hub)(?:$|[-_:/])/iu;
const prohibitedFeatures =
  /(?:download-binaries|fetch-models|copy-dylibs|Win32_Network|WinSock|WinHttp|WinInet)/iu;

export function forbiddenNetworkDependencies(tree) {
  return [
    ...new Set(
      tree
        .split(/\r?\n/u)
        .map((line) => line.trim())
        .filter((line) => {
          const [pkg] = line.split(' ');
          return networking.test(pkg) || prohibitedFeatures.test(line);
        }),
    ),
  ];
}

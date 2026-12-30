// The config methods that only set up what never changes the pages a build writes: 11ty's watcher
// and dev server, its log and its checks. The one list of them: the recorder reads it here, and
// `init` and the build through `brrrty_node::harmless_methods`, which takes the lines that hold
// one quoted name.
const HARMLESS = new Set([
  "addWatchTarget",
  "setWatchThrottleWaitTime",
  "setWatchJavaScriptDependencies",
  "setChokidarConfig",
  "setServerOptions",
  "setServerPassthroughCopyBehavior",
  "setBrowserSyncConfig",
  "browserSyncConfig",
  "setQuietMode",
  "setFreezeReservedData",
  "setUseTemplateCache",
  "addLinter",
]);

#pragma once
#import <Foundation/Foundation.h>
#import <xpc/xpc.h>

#define PICO_SERVICE "com.qzj.pico.tun"
// A changed protocol, application version or pinned core requires a new registration.
#define PICO_PROTOCOL "3/" PICO_APP_VERSION "/" PICO_CORE_HASH
enum { Probe = 1, Prepare, StageAsset, StartCore, StopCore, CoreStatus, VerifyPortOwner, ConnectController, CommitConfig, NetworkStatus };
enum { Ready, Missing, InstallFailed, Unsupported, InvalidBundle, Incompatible, Unavailable,
       Conflict, NetworkFailure, WrongOwner, CleanupRequired, Denied, LaunchFailed, PortConflict, CoreExited,
       CoreError, CoreWarning };

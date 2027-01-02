#pragma once
#import <Security/Security.h>
#import <xpc/xpc.h>

// A CDHash identifies this exact build, including with an ad-hoc signature.
// Never accept an identifier or executable name alone as proof of identity.
static inline BOOL validHash(const char *hash) {
    return hash && strlen(hash) == 40 && strspn(hash, "0123456789abcdef") == 40;
}

static inline NSString *hashRequirement(const char *hash) {
    return [NSString stringWithFormat:@"cdhash H\"%s\"", hash];
}

static inline BOOL pinPeer(xpc_connection_t connection, const char *hash) {
    if (@available(macOS 12.0, *)) {
        return connection && validHash(hash) &&
            xpc_connection_set_peer_code_signing_requirement(connection, hashRequirement(hash).UTF8String) == 0;
    }
    return NO;
}

static inline NSString *codeHash(SecStaticCodeRef code) {
    CFDictionaryRef info = NULL;
    if (!code || SecCodeCopySigningInformation(code, kSecCSDefaultFlags, &info)) return nil;
    NSDictionary *signature = CFBridgingRelease(info);
    NSData *hash = signature[(__bridge NSString *)kSecCodeInfoUnique];
    if (hash.length != 20) return nil;
    const unsigned char *bytes = hash.bytes;
    NSMutableString *hex = [NSMutableString stringWithCapacity:40];
    for (int i = 0; i < 20; ++i) [hex appendFormat:@"%02x", bytes[i]];
    return hex;
}

static inline BOOL processMatches(pid_t pid, const char *hash) {
    if (pid <= 1 || !validHash(hash)) return NO;
    SecCodeRef code = NULL;
    SecRequirementRef requirement = NULL;
    NSDictionary *attributes = @{(__bridge NSString *)kSecGuestAttributePid: @(pid)};
    BOOL ok = SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attributes,
        kSecCSDefaultFlags, &code) == errSecSuccess &&
        SecRequirementCreateWithString((__bridge CFStringRef)hashRequirement(hash),
            kSecCSDefaultFlags, &requirement) == errSecSuccess &&
        SecCodeCheckValidity(code, kSecCSDefaultFlags, requirement) == errSecSuccess;
    if (code) CFRelease(code);
    if (requirement) CFRelease(requirement);
    return ok;
}

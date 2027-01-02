#!/usr/bin/env python3
"""Deterministic generator for app/Pico.xcodeproj/project.pbxproj.

Targets:
  - PicoCoreKit (static library): Bridge, App controllers, MenuBar, Features (Swift 6 strict concurrency)
  - Pico (macOS .app): main.swift + Info.plist + Assets + LaunchAgent plist, links PicoCoreKit + libpico_ffi.a
  - PicoAppTests (unit-test bundle): XCTest suite linking PicoCoreKit + libpico_ffi.a
"""

import hashlib
import os
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
APP_DIR = REPO_ROOT / "app"
PROJ_DIR = APP_DIR / "Pico.xcodeproj"


def uid(seed: str) -> str:
    return hashlib.sha1(seed.encode("utf-8")).hexdigest()[:24].upper()


COREKIT_SOURCES = [
    "PicoApp/Bridge/PicoFFIError.swift",
    "PicoApp/Bridge/Models/JSONValue.swift",
    "PicoApp/Bridge/Models/CoreModels.swift",
    "PicoApp/Bridge/Models/TrafficModels.swift",
    "PicoApp/Bridge/Models/SystemModels.swift",
    "PicoApp/Bridge/FFIRouter.swift",
    "PicoApp/Bridge/PicoCoreClient.swift",
    "PicoApp/Bridge/PicoCoreClient+API.swift",
    "PicoApp/Features/Localization.swift",
    "PicoApp/Features/MenuPopoverView.swift",
    "PicoApp/Features/MainWindowView.swift",
    "PicoApp/App/AppBootstrap.swift",
    "PicoApp/App/WindowSessionStore.swift",
    "PicoApp/App/AppearanceController.swift",
    "PicoApp/App/ShellCoordinator.swift",
    "PicoApp/App/LoginItemController.swift",
    "PicoApp/App/PicoAppModel.swift",
    "PicoApp/App/WindowCoordinator.swift",
    "PicoApp/App/TerminationCoordinator.swift",
    "PicoApp/App/AppDelegate.swift",
    "PicoApp/MenuBar/StatusItemRenderer.swift",
    "PicoApp/MenuBar/MenuBarController.swift",
]

APP_SOURCES = [
    "PicoApp/App/main.swift",
]

APP_RESOURCES = [
    "PicoApp/Resources/Assets",
]

TEST_SOURCES = [
    "PicoAppTests/ABILayoutAndCapabilityTests.swift",
    "PicoAppTests/RequestStateMachineAndRaceTests.swift",
    "PicoAppTests/WindowAndMenuBarTests.swift",
    "PicoAppTests/EndToEndAndFaultTests.swift",
]


def file_type(path: str) -> str:
    if path.endswith(".swift"):
        return "sourcecode.swift"
    if path.endswith(".plist"):
        return "text.plist.xml"
    if path.endswith(".h"):
        return "sourcecode.c.h"
    if path.endswith("Assets"):
        return "folder"
    return "text"


def generate() -> str:
    for rel in COREKIT_SOURCES + APP_SOURCES + APP_RESOURCES + TEST_SOURCES:
        assert (APP_DIR / rel).exists(), f"Missing path: {APP_DIR / rel}"

    pbx_file_refs = []
    pbx_build_files = []

    def add_file_ref(rel_path: str) -> str:
        ref_id = uid(f"fileref:{rel_path}")
        name = Path(rel_path).name
        ft = file_type(rel_path)
        pbx_file_refs.append(
            f'\t\t{ref_id} /* {name} */ = {{isa = PBXFileReference; lastKnownFileType = {ft}; name = "{name}"; path = "{rel_path}"; sourceTree = "<group>"; }};'
        )
        return ref_id

    def add_build_file(tag: str, ref_id: str, name: str) -> str:
        bf_id = uid(f"buildfile:{tag}:{ref_id}")
        pbx_build_files.append(
            f"\t\t{bf_id} /* {name} */ = {{isa = PBXBuildFile; fileRef = {ref_id} /* {name} */; }};"
        )
        return bf_id

    corekit_refs = [(p, add_file_ref(p)) for p in COREKIT_SOURCES]
    app_src_refs = [(p, add_file_ref(p)) for p in APP_SOURCES]
    app_res_refs = [(p, add_file_ref(p)) for p in APP_RESOURCES]
    test_refs = [(p, add_file_ref(p)) for p in TEST_SOURCES]
    info_plist_ref = add_file_ref("PicoApp/Resources/Info.plist")
    launch_agent_ref = add_file_ref("PicoApp/Resources/LaunchAgents/com.qzj.pico.launcher.plist")

    # Product file references
    prod_corekit_ref = uid("product:libPicoCoreKit.a")
    prod_app_ref = uid("product:Pico.app")
    prod_tests_ref = uid("product:PicoAppTests.xctest")
    pbx_file_refs.extend([
        f'\t\t{prod_corekit_ref} /* libPicoCoreKit.a */ = {{isa = PBXFileReference; explicitFileType = archive.ar; includeInIndex = 0; path = libPicoCoreKit.a; sourceTree = BUILT_PRODUCTS_DIR; }};',
        f'\t\t{prod_app_ref} /* Pico.app */ = {{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = Pico.app; sourceTree = BUILT_PRODUCTS_DIR; }};',
        f'\t\t{prod_tests_ref} /* PicoAppTests.xctest */ = {{isa = PBXFileReference; explicitFileType = wrapper.cfbundle; includeInIndex = 0; path = PicoAppTests.xctest; sourceTree = BUILT_PRODUCTS_DIR; }};',
    ])

    corekit_src_bfs = [add_build_file("corekit", rid, Path(p).name) for p, rid in corekit_refs]
    app_src_bfs = [add_build_file("app", rid, Path(p).name) for p, rid in app_src_refs]
    app_res_bfs = [add_build_file("appres", rid, Path(p).name) for p, rid in app_res_refs]
    test_src_bfs = [add_build_file("tests", rid, Path(p).name) for p, rid in test_refs]

    app_link_corekit_bf = add_build_file("app-link", prod_corekit_ref, "libPicoCoreKit.a")
    tests_link_corekit_bf = add_build_file("tests-link", prod_corekit_ref, "libPicoCoreKit.a")

    # IDs for groups, targets, phases, configs
    root_group = uid("group:root")
    src_group = uid("group:PicoApp")
    tests_group = uid("group:PicoAppTests")
    products_group = uid("group:Products")

    t_corekit = uid("target:PicoCoreKit")
    t_app = uid("target:Pico")
    t_tests = uid("target:PicoAppTests")

    dep_app_corekit = uid("dep:app->corekit")
    dep_tests_corekit = uid("dep:tests->corekit")
    proxy_corekit = uid("proxy:corekit")

    ph_corekit_src = uid("phase:corekit:sources")
    ph_app_src = uid("phase:app:sources")
    ph_app_fw = uid("phase:app:frameworks")
    ph_app_res = uid("phase:app:resources")
    ph_tests_src = uid("phase:tests:sources")
    ph_tests_fw = uid("phase:tests:frameworks")

    proj_id = uid("project:Pico")
    cfg_list_proj = uid("cfglist:project")
    cfg_list_corekit = uid("cfglist:corekit")
    cfg_list_app = uid("cfglist:app")
    cfg_list_tests = uid("cfglist:tests")

    cfg_proj_dbg = uid("cfg:project:Debug")
    cfg_proj_rel = uid("cfg:project:Release")
    cfg_ck_dbg = uid("cfg:corekit:Debug")
    cfg_ck_rel = uid("cfg:corekit:Release")
    cfg_app_dbg = uid("cfg:app:Debug")
    cfg_app_rel = uid("cfg:app:Release")
    cfg_tst_dbg = uid("cfg:tests:Debug")
    cfg_tst_rel = uid("cfg:tests:Release")

    common_link_flags = (
        '"-lpico_ffi", '
        '"-framework", "Foundation", '
        '"-framework", "AppKit", '
        '"-framework", "SwiftUI", '
        '"-framework", "ServiceManagement", '
        '"-framework", "IOKit", '
        '"-framework", "SystemConfiguration", '
        '"-framework", "Security", '
        '"-framework", "UniformTypeIdentifiers", '
        '"-lresolv", "-lz", "-liconv", "-lc++"'
    )

    def fmt_list(items):
        return "\n".join(f"\t\t\t\t{i}," for i in items)

    project_children = [src_group, tests_group, products_group]
    src_group_children = [rid for _, rid in corekit_refs + app_src_refs + app_res_refs] + [info_plist_ref, launch_agent_ref]
    tests_group_children = [rid for _, rid in test_refs]
    products_children = [prod_corekit_ref, prod_app_ref, prod_tests_ref]

    return f"""// !$*UTF8*$!
{{
\tarchiveVersion = 1;
\tclasses = {{
\t}};
\tobjectVersion = 56;
\tobjects = {{

/* Begin PBXBuildFile section */
{chr(10).join(pbx_build_files)}
/* End PBXBuildFile section */

/* Begin PBXContainerItemProxy section */
\t\t{proxy_corekit} /* PBXContainerItemProxy */ = {{
\t\t\tisa = PBXContainerItemProxy;
\t\t\tcontainerPortal = {proj_id} /* Project object */;
\t\t\tproxyType = 1;
\t\t\tremoteGlobalIDString = {t_corekit};
\t\t\tremoteInfo = PicoCoreKit;
\t\t}};
/* End PBXContainerItemProxy section */

/* Begin PBXFileReference section */
{chr(10).join(pbx_file_refs)}
/* End PBXFileReference section */

/* Begin PBXFrameworksBuildPhase section */
\t\t{ph_app_fw} /* Frameworks */ = {{
\t\t\tisa = PBXFrameworksBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
\t\t\t\t{app_link_corekit_bf} /* libPicoCoreKit.a */,
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
\t\t{ph_tests_fw} /* Frameworks */ = {{
\t\t\tisa = PBXFrameworksBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
\t\t\t\t{tests_link_corekit_bf} /* libPicoCoreKit.a */,
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
/* End PBXFrameworksBuildPhase section */

/* Begin PBXGroup section */
\t\t{root_group} = {{
\t\t\tisa = PBXGroup;
\t\t\tchildren = (
{fmt_list(project_children)}
\t\t\t);
\t\t\tsourceTree = "<group>";
\t\t}};
\t\t{src_group} /* PicoApp */ = {{
\t\t\tisa = PBXGroup;
\t\t\tchildren = (
{fmt_list(src_group_children)}
\t\t\t);
\t\t\tname = PicoApp;
\t\t\tsourceTree = "<group>";
\t\t}};
\t\t{tests_group} /* PicoAppTests */ = {{
\t\t\tisa = PBXGroup;
\t\t\tchildren = (
{fmt_list(tests_group_children)}
\t\t\t);
\t\t\tname = PicoAppTests;
\t\t\tsourceTree = "<group>";
\t\t}};
\t\t{products_group} /* Products */ = {{
\t\t\tisa = PBXGroup;
\t\t\tchildren = (
{fmt_list(products_children)}
\t\t\t);
\t\t\tname = Products;
\t\t\tsourceTree = "<group>";
\t\t}};
/* End PBXGroup section */

/* Begin PBXNativeTarget section */
\t\t{t_corekit} /* PicoCoreKit */ = {{
\t\t\tisa = PBXNativeTarget;
\t\t\tbuildConfigurationList = {cfg_list_corekit};
\t\t\tbuildPhases = (
\t\t\t\t{ph_corekit_src} /* Sources */,
\t\t\t);
\t\t\tbuildRules = (
\t\t\t);
\t\t\tdependencies = (
\t\t\t);
\t\t\tname = PicoCoreKit;
\t\t\tproductName = PicoCoreKit;
\t\t\tproductReference = {prod_corekit_ref} /* libPicoCoreKit.a */;
\t\t\tproductType = "com.apple.product-type.library.static";
\t\t}};
\t\t{t_app} /* Pico */ = {{
\t\t\tisa = PBXNativeTarget;
\t\t\tbuildConfigurationList = {cfg_list_app};
\t\t\tbuildPhases = (
\t\t\t\t{ph_app_src} /* Sources */,
\t\t\t\t{ph_app_fw} /* Frameworks */,
\t\t\t\t{ph_app_res} /* Resources */,
\t\t\t);
\t\t\tbuildRules = (
\t\t\t);
\t\t\tdependencies = (
\t\t\t\t{dep_app_corekit} /* PBXTargetDependency */,
\t\t\t);
\t\t\tname = Pico;
\t\t\tproductName = Pico;
\t\t\tproductReference = {prod_app_ref} /* Pico.app */;
\t\t\tproductType = "com.apple.product-type.application";
\t\t}};
\t\t{t_tests} /* PicoAppTests */ = {{
\t\t\tisa = PBXNativeTarget;
\t\t\tbuildConfigurationList = {cfg_list_tests};
\t\t\tbuildPhases = (
\t\t\t\t{ph_tests_src} /* Sources */,
\t\t\t\t{ph_tests_fw} /* Frameworks */,
\t\t\t);
\t\t\tbuildRules = (
\t\t\t);
\t\t\tdependencies = (
\t\t\t\t{dep_tests_corekit} /* PBXTargetDependency */,
\t\t\t);
\t\t\tname = PicoAppTests;
\t\t\tproductName = PicoAppTests;
\t\t\tproductReference = {prod_tests_ref} /* PicoAppTests.xctest */;
\t\t\tproductType = "com.apple.product-type.bundle.unit-test";
\t\t}};
/* End PBXNativeTarget section */

/* Begin PBXProject section */
\t\t{proj_id} /* Project object */ = {{
\t\t\tisa = PBXProject;
\t\t\tattributes = {{
\t\t\t\tBuildIndependentTargetsInParallel = 1;
\t\t\t\tLastSwiftUpdateCheck = 1600;
\t\t\t\tLastUpgradeCheck = 1600;
\t\t\t}};
\t\t\tbuildConfigurationList = {cfg_list_proj};
\t\t\tcompatibilityVersion = "Xcode 14.0";
\t\t\tdevelopmentRegion = zh-Hans;
\t\t\thasScannedForEncodings = 0;
\t\t\tknownRegions = (
\t\t\t\ten,
\t\t\t\tzh-Hans,
\t\t\t\tBase,
\t\t\t);
\t\t\tmainGroup = {root_group};
\t\t\tproductRefGroup = {products_group} /* Products */;
\t\t\tprojectDirPath = "";
\t\t\tprojectRoot = "";
\t\t\ttargets = (
\t\t\t\t{t_corekit} /* PicoCoreKit */,
\t\t\t\t{t_app} /* Pico */,
\t\t\t\t{t_tests} /* PicoAppTests */,
\t\t\t);
\t\t}};
/* End PBXProject section */

/* Begin PBXResourcesBuildPhase section */
\t\t{ph_app_res} /* Resources */ = {{
\t\t\tisa = PBXResourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
{fmt_list(app_res_bfs)}
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
/* End PBXResourcesBuildPhase section */

/* Begin PBXSourcesBuildPhase section */
\t\t{ph_corekit_src} /* Sources */ = {{
\t\t\tisa = PBXSourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
{fmt_list(corekit_src_bfs)}
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
\t\t{ph_app_src} /* Sources */ = {{
\t\t\tisa = PBXSourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
{fmt_list(app_src_bfs)}
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
\t\t{ph_tests_src} /* Sources */ = {{
\t\t\tisa = PBXSourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
{fmt_list(test_src_bfs)}
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t}};
/* End PBXSourcesBuildPhase section */

/* Begin PBXTargetDependency section */
\t\t{dep_app_corekit} /* PBXTargetDependency */ = {{
\t\t\tisa = PBXTargetDependency;
\t\t\ttarget = {t_corekit} /* PicoCoreKit */;
\t\t\ttargetProxy = {proxy_corekit} /* PBXContainerItemProxy */;
\t\t}};
\t\t{dep_tests_corekit} /* PBXTargetDependency */ = {{
\t\t\tisa = PBXTargetDependency;
\t\t\ttarget = {t_corekit} /* PicoCoreKit */;
\t\t\ttargetProxy = {proxy_corekit} /* PBXContainerItemProxy */;
\t\t}};
/* End PBXTargetDependency section */

/* Begin XCBuildConfiguration section */
\t\t{cfg_proj_dbg} /* Debug */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tARCHS = "$(NATIVE_ARCH_ACTUAL)";
\t\t\t\tCLANG_ENABLE_MODULES = YES;
\t\t\t\tCODE_SIGN_IDENTITY = "-";
\t\t\t\tCODE_SIGN_STYLE = Manual;
\t\t\t\tCOMBINE_HIDPI_IMAGES = YES;
\t\t\t\tDEBUG_INFORMATION_FORMAT = dwarf;
\t\t\t\tENABLE_DEBUG_DYLIB = NO;
\t\t\t\tENABLE_STRICT_OBJC_MSGSEND = YES;
\t\t\t\tENABLE_TESTABILITY = YES;
\t\t\t\tGCC_OPTIMIZATION_LEVEL = 0;
\t\t\t\tMACOSX_DEPLOYMENT_TARGET = 14.4;
\t\t\t\tONLY_ACTIVE_ARCH = YES;
\t\t\t\tPICO_RUST_PROFILE = debug;
\t\t\t\tPICO_RUST_TARGET = "aarch64-apple-darwin";
\t\t\t\t"PICO_RUST_TARGET[arch=x86_64]" = "x86_64-apple-darwin";
\t\t\t\tPICO_FFI_LIB_DIR = "$(SRCROOT)/../core/target/$(PICO_RUST_TARGET)/$(PICO_RUST_PROFILE)";
\t\t\t\tSDKROOT = macosx;
\t\t\t\tSWIFT_ACTIVE_COMPILATION_CONDITIONS = "DEBUG";
\t\t\t\tSWIFT_INCLUDE_PATHS = (
\t\t\t\t\t"$(SRCROOT)/PicoApp/Bridge/CPicoFFI",
\t\t\t\t\t"$(SRCROOT)/../core/pico-ffi/include",
\t\t\t\t);
\t\t\t\tSWIFT_OPTIMIZATION_LEVEL = "-Onone";
\t\t\t\tSWIFT_STRICT_CONCURRENCY = complete;
\t\t\t\tSWIFT_TREAT_WARNINGS_AS_ERRORS = YES;
\t\t\t\tSWIFT_VERSION = 6.0;
\t\t\t}};
\t\t\tname = Debug;
\t\t}};
\t\t{cfg_proj_rel} /* Release */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tARCHS = "$(NATIVE_ARCH_ACTUAL)";
\t\t\t\tCLANG_ENABLE_MODULES = YES;
\t\t\t\tCODE_SIGN_IDENTITY = "-";
\t\t\t\tCODE_SIGN_STYLE = Manual;
\t\t\t\tCOMBINE_HIDPI_IMAGES = YES;
\t\t\t\tDEBUG_INFORMATION_FORMAT = "dwarf-with-dsym";
\t\t\t\tENABLE_DEBUG_DYLIB = NO;
\t\t\t\tENABLE_STRICT_OBJC_MSGSEND = YES;
\t\t\t\tMACOSX_DEPLOYMENT_TARGET = 14.4;
\t\t\t\tONLY_ACTIVE_ARCH = YES;
\t\t\t\tPICO_RUST_PROFILE = release;
\t\t\t\tPICO_RUST_TARGET = "aarch64-apple-darwin";
\t\t\t\t"PICO_RUST_TARGET[arch=x86_64]" = "x86_64-apple-darwin";
\t\t\t\tPICO_FFI_LIB_DIR = "$(SRCROOT)/../core/target/$(PICO_RUST_TARGET)/$(PICO_RUST_PROFILE)";
\t\t\t\tSDKROOT = macosx;
\t\t\t\tSWIFT_COMPILATION_MODE = wholemodule;
\t\t\t\tSWIFT_INCLUDE_PATHS = (
\t\t\t\t\t"$(SRCROOT)/PicoApp/Bridge/CPicoFFI",
\t\t\t\t\t"$(SRCROOT)/../core/pico-ffi/include",
\t\t\t\t);
\t\t\t\tSWIFT_OPTIMIZATION_LEVEL = "-O";
\t\t\t\tSWIFT_STRICT_CONCURRENCY = complete;
\t\t\t\tSWIFT_TREAT_WARNINGS_AS_ERRORS = YES;
\t\t\t\tSWIFT_VERSION = 6.0;
\t\t\t}};
\t\t\tname = Release;
\t\t}};
\t\t{cfg_ck_dbg} /* Debug */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tPRODUCT_NAME = PicoCoreKit;
\t\t\t\tSKIP_INSTALL = YES;
\t\t\t}};
\t\t\tname = Debug;
\t\t}};
\t\t{cfg_ck_rel} /* Release */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tPRODUCT_NAME = PicoCoreKit;
\t\t\t\tSKIP_INSTALL = YES;
\t\t\t}};
\t\t\tname = Release;
\t\t}};
\t\t{cfg_app_dbg} /* Debug */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tINFOPLIST_FILE = PicoApp/Resources/Info.plist;
\t\t\t\tLD_RUNPATH_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"@executable_path/../Frameworks",
\t\t\t\t);
\t\t\t\tLIBRARY_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"$(PICO_FFI_LIB_DIR)",
\t\t\t\t);
\t\t\t\tOTHER_LDFLAGS = (
\t\t\t\t\t{common_link_flags},
\t\t\t\t);
\t\t\t\tPRODUCT_BUNDLE_IDENTIFIER = com.qzj.pico.dev;
\t\t\t\tPRODUCT_NAME = Pico;
\t\t\t}};
\t\t\tname = Debug;
\t\t}};
\t\t{cfg_app_rel} /* Release */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tINFOPLIST_FILE = PicoApp/Resources/Info.plist;
\t\t\t\tLD_RUNPATH_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"@executable_path/../Frameworks",
\t\t\t\t);
\t\t\t\tLIBRARY_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"$(PICO_FFI_LIB_DIR)",
\t\t\t\t);
\t\t\t\tOTHER_LDFLAGS = (
\t\t\t\t\t{common_link_flags},
\t\t\t\t);
\t\t\t\tPRODUCT_BUNDLE_IDENTIFIER = com.qzj.pico;
\t\t\t\tPRODUCT_NAME = Pico;
\t\t\t}};
\t\t\tname = Release;
\t\t}};
\t\t{cfg_tst_dbg} /* Debug */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tGENERATE_INFOPLIST_FILE = YES;
\t\t\t\tLD_RUNPATH_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"@executable_path/../Frameworks",
\t\t\t\t\t"@loader_path/../Frameworks",
\t\t\t\t);
\t\t\t\tLIBRARY_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"$(PICO_FFI_LIB_DIR)",
\t\t\t\t);
\t\t\t\tOTHER_LDFLAGS = (
\t\t\t\t\t{common_link_flags},
\t\t\t\t);
\t\t\t\tPRODUCT_BUNDLE_IDENTIFIER = com.qzj.pico.tests;
\t\t\t\tPRODUCT_NAME = PicoAppTests;
\t\t\t}};
\t\t\tname = Debug;
\t\t}};
\t\t{cfg_tst_rel} /* Release */ = {{
\t\t\tisa = XCBuildConfiguration;
\t\t\tbuildSettings = {{
\t\t\t\tGENERATE_INFOPLIST_FILE = YES;
\t\t\t\tLD_RUNPATH_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"@executable_path/../Frameworks",
\t\t\t\t\t"@loader_path/../Frameworks",
\t\t\t\t);
\t\t\t\tLIBRARY_SEARCH_PATHS = (
\t\t\t\t\t"$(inherited)",
\t\t\t\t\t"$(PICO_FFI_LIB_DIR)",
\t\t\t\t);
\t\t\t\tOTHER_LDFLAGS = (
\t\t\t\t\t{common_link_flags},
\t\t\t\t);
\t\t\t\tPRODUCT_BUNDLE_IDENTIFIER = com.qzj.pico.tests;
\t\t\t\tPRODUCT_NAME = PicoAppTests;
\t\t\t}};
\t\t\tname = Release;
\t\t}};
/* End XCBuildConfiguration section */

/* Begin XCConfigurationList section */
\t\t{cfg_list_proj} /* Build configuration list for PBXProject "Pico" */ = {{
\t\t\tisa = XCConfigurationList;
\t\t\tbuildConfigurations = (
\t\t\t\t{cfg_proj_dbg} /* Debug */,
\t\t\t\t{cfg_proj_rel} /* Release */,
\t\t\t);
\t\t\tdefaultConfigurationIsVisible = 0;
\t\t\tdefaultConfigurationName = Debug;
\t\t}};
\t\t{cfg_list_corekit} /* Build configuration list for PBXNativeTarget "PicoCoreKit" */ = {{
\t\t\tisa = XCConfigurationList;
\t\t\tbuildConfigurations = (
\t\t\t\t{cfg_ck_dbg} /* Debug */,
\t\t\t\t{cfg_ck_rel} /* Release */,
\t\t\t);
\t\t\tdefaultConfigurationIsVisible = 0;
\t\t\tdefaultConfigurationName = Debug;
\t\t}};
\t\t{cfg_list_app} /* Build configuration list for PBXNativeTarget "Pico" */ = {{
\t\t\tisa = XCConfigurationList;
\t\t\tbuildConfigurations = (
\t\t\t\t{cfg_app_dbg} /* Debug */,
\t\t\t\t{cfg_app_rel} /* Release */,
\t\t\t);
\t\t\tdefaultConfigurationIsVisible = 0;
\t\t\tdefaultConfigurationName = Debug;
\t\t}};
\t\t{cfg_list_tests} /* Build configuration list for PBXNativeTarget "PicoAppTests" */ = {{
\t\t\tisa = XCConfigurationList;
\t\t\tbuildConfigurations = (
\t\t\t\t{cfg_tst_dbg} /* Debug */,
\t\t\t\t{cfg_tst_rel} /* Release */,
\t\t\t);
\t\t\tdefaultConfigurationIsVisible = 0;
\t\t\tdefaultConfigurationName = Debug;
\t\t}};
/* End XCConfigurationList section */
\t}};
\trootObject = {proj_id} /* Project object */;
}}
"""


def write_scheme():
    schemes_dir = PROJ_DIR / "xcshareddata" / "xcschemes"
    schemes_dir.mkdir(parents=True, exist_ok=True)
    t_app = uid("target:Pico")
    t_tests = uid("target:PicoAppTests")
    scheme_xml = f"""<?xml version="1.0" encoding="UTF-8"?>
<Scheme
   LastUpgradeVersion = "1600"
   version = "1.7">
   <BuildAction
      parallelizeBuildables = "YES"
      buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry
            buildForTesting = "YES"
            buildForRunning = "YES"
            buildForProfiling = "YES"
            buildForArchiving = "YES"
            buildForAnalyzing = "YES">
            <BuildableReference
               BuildableIdentifier = "primary"
               BlueprintIdentifier = "{t_app}"
               BuildableName = "Pico.app"
               BlueprintName = "Pico"
               ReferencedContainer = "container:Pico.xcodeproj">
            </BuildableReference>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <TestAction
      buildConfiguration = "Debug"
      selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB"
      selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB"
      shouldUseLaunchSchemeArgsEnv = "YES">
      <Testables>
         <TestableReference
            skipped = "NO">
            <BuildableReference
               BuildableIdentifier = "primary"
               BlueprintIdentifier = "{t_tests}"
               BuildableName = "PicoAppTests.xctest"
               BlueprintName = "PicoAppTests"
               ReferencedContainer = "container:Pico.xcodeproj">
            </BuildableReference>
         </TestableReference>
      </Testables>
   </TestAction>
   <LaunchAction
      buildConfiguration = "Debug"
      selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB"
      selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB"
      launchStyle = "0"
      useCustomWorkingDirectory = "NO"
      ignoresPersistentStateOnLaunch = "NO"
      debugDocumentVersioning = "YES"
      allowLocationSimulation = "YES">
      <BuildableProductRunnable
         runnableDebuggingMode = "0">
         <BuildableReference
            BuildableIdentifier = "primary"
            BlueprintIdentifier = "{t_app}"
            BuildableName = "Pico.app"
            BlueprintName = "Pico"
            ReferencedContainer = "container:Pico.xcodeproj">
         </BuildableReference>
      </BuildableProductRunnable>
   </LaunchAction>
   <ArchiveAction
      buildConfiguration = "Release"
      revealArchiveInOrganizer = "YES">
   </ArchiveAction>
</Scheme>
"""
    (schemes_dir / "Pico.xcscheme").write_text(scheme_xml, encoding="utf-8")


def main():
    PROJ_DIR.mkdir(parents=True, exist_ok=True)
    pbxproj = generate()
    (PROJ_DIR / "project.pbxproj").write_text(pbxproj, encoding="utf-8")
    write_scheme()
    print(f"Generated {PROJ_DIR / 'project.pbxproj'} and shared scheme Pico.xcscheme")


if __name__ == "__main__":
    main()

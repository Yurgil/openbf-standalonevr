#include <EGL/egl.h>
#include <android/log.h>
#include <android/native_window_jni.h>
#include <jni.h>
#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define XR_USE_PLATFORM_ANDROID
#define XR_USE_GRAPHICS_API_OPENGL_ES
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>

enum {
    SCREEN_ASPECT_WIDTH = 16, SCREEN_ASPECT_HEIGHT = 9,
    FLAT_SCALE = 120, BASELINE_SCALE = 80, EYE_COUNT = 2,
    // Quest 3 stereo target, bounded by the runtime's per-eye and atlas sizes.
    TARGET_EYE_WIDTH = 1680, TARGET_EYE_HEIGHT = 1760,
};
enum { SUBMIT_NONE, SUBMIT_FLAT, SUBMIT_STEREO };
enum {
    LEFT_STICK, RIGHT_STICK, LEFT_TRIGGER, RIGHT_TRIGGER, LEFT_GRIP, RIGHT_GRIP,
    A, B, X, Y, LEFT_CLICK, RIGHT_CLICK, MENU, LEFT_THUMBREST, RIGHT_THUMBREST,
    RIGHT_GRIP_POSE, RIGHT_AIM_POSE, LEFT_GRIP_POSE, LEFT_AIM_POSE,
    LEFT_HAPTIC, RIGHT_HAPTIC, ACTION_COUNT
};

// Corresponds to TouchSample in openxr.rs. Button bits use the Action index.
typedef struct {
    float axes[4];
    uint32_t buttons;
    uint32_t active_buttons;
    uint32_t focused;
    XrTime y_change_time_ns;
    XrTime x_change_time_ns;
    XrTime r3_change_time_ns;
} TouchSample;

_Static_assert(sizeof(TouchSample) == 56, "TouchSample ABI does not match Rust");

// Matches XrView in openxr.rs. The rectangles are top-left Android Surface pixels.
typedef struct {
    float position[3];
    float orientation[4];
    float fov[4];
    uint32_t rect[4];
} OpenBfView;

_Static_assert(sizeof(OpenBfView) == 60, "OpenBfView ABI does not match Rust");

// Matches XrPose in openxr.rs; an all-zero entry means tracking is unavailable.
typedef struct {
    float position[3];
    float orientation[4];
    uint32_t tracked;
} OpenBfPose;

_Static_assert(sizeof(OpenBfPose) == 32, "OpenBfPose ABI does not match Rust");

enum { POSE_COUNT = LEFT_HAPTIC - RIGHT_GRIP_POSE };

typedef struct {
    JavaVM *vm;
    PFN_xrCreateSwapchainAndroidSurfaceKHR create_surface;
    PFN_xrGetVisibilityMaskKHR get_visibility_mask;
    XrInstance instance;
    XrSession session;
    XrSpace local, view;
    XrSwapchain swapchain;
    XrActionSet actions;
    XrAction action[ACTION_COUNT];
    XrSpace hand_spaces[POSE_COUNT];
    XrSessionState state;
    XrFrameState frame;
    XrPosef screen;
    XrView eyes[EYE_COUNT];
    XrTime local_change_at;
    uint32_t tracking_epoch;
    uint32_t visibility_pending;
    uint32_t width, height, last_submission;
    uint32_t flat_scale, eye_width, eye_height;
    bool running, frame_open, positioned, flip_vertical, actions_synced;
    bool views_valid, projection_rejected, synchronous_surface, touch_plus;
    bool native_vulkan, native_failed;
    uint32_t atlas_width, atlas_height, native_image;
    XrViewStateFlags last_view_flags;
    ANativeWindow *window;
    EGLDisplay display;
    EGLContext context;
    EGLSurface pbuffer;
} OpenBfXr;

static bool ok(XrResult result, const char *call) {
    if (XR_SUCCEEDED(result)) return true;
    __android_log_print(ANDROID_LOG_ERROR, "OpenBFXR", "%s: %d", call, result);
    return false;
}

#define CHECK(call) ok((call), #call)
#define PROC(instance, name, out) CHECK(xrGetInstanceProcAddr(instance, #name, (PFN_xrVoidFunction *)&out))

static const struct {
    const char *name;
    const char *path;
    XrActionType type;
} bindings[ACTION_COUNT] = {
    {"left_stick", "/user/hand/left/input/thumbstick", XR_ACTION_TYPE_VECTOR2F_INPUT},
    {"right_stick", "/user/hand/right/input/thumbstick", XR_ACTION_TYPE_VECTOR2F_INPUT},
    {"left_trigger", "/user/hand/left/input/trigger/value", XR_ACTION_TYPE_FLOAT_INPUT},
    {"right_trigger", "/user/hand/right/input/trigger/value", XR_ACTION_TYPE_FLOAT_INPUT},
    {"left_grip", "/user/hand/left/input/squeeze/value", XR_ACTION_TYPE_FLOAT_INPUT},
    {"right_grip", "/user/hand/right/input/squeeze/value", XR_ACTION_TYPE_FLOAT_INPUT},
    {"button_a", "/user/hand/right/input/a/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"button_b", "/user/hand/right/input/b/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"button_x", "/user/hand/left/input/x/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"button_y", "/user/hand/left/input/y/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"left_click", "/user/hand/left/input/thumbstick/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"right_click", "/user/hand/right/input/thumbstick/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"menu", "/user/hand/left/input/menu/click", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"left_thumbrest", "/user/hand/left/input/thumbrest/touch", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"right_thumbrest", "/user/hand/right/input/thumbrest/touch", XR_ACTION_TYPE_BOOLEAN_INPUT},
    {"right_grip_pose", "/user/hand/right/input/grip/pose", XR_ACTION_TYPE_POSE_INPUT},
    {"right_aim_pose", "/user/hand/right/input/aim/pose", XR_ACTION_TYPE_POSE_INPUT},
    {"left_grip_pose", "/user/hand/left/input/grip/pose", XR_ACTION_TYPE_POSE_INPUT},
    {"left_aim_pose", "/user/hand/left/input/aim/pose", XR_ACTION_TYPE_POSE_INPUT},
    {"left_haptic", "/user/hand/left/output/haptic", XR_ACTION_TYPE_VIBRATION_OUTPUT},
    {"right_haptic", "/user/hand/right/output/haptic", XR_ACTION_TYPE_VIBRATION_OUTPUT},
};

static bool create_actions(OpenBfXr *xr, bool touch_plus) {
    XrActionSetCreateInfo set = { .type = XR_TYPE_ACTION_SET_CREATE_INFO,
        .actionSetName = "touch", .localizedActionSetName = "Quest Touch" };
    if (!CHECK(xrCreateActionSet(xr->instance, &set, &xr->actions))) return false;
    XrActionSuggestedBinding suggested[ACTION_COUNT];
    for (int i = 0; i < ACTION_COUNT; ++i) {
        XrActionCreateInfo action = { .type = XR_TYPE_ACTION_CREATE_INFO, .actionType = bindings[i].type };
        snprintf(action.actionName, sizeof action.actionName, "%s", bindings[i].name);
        snprintf(action.localizedActionName, sizeof action.localizedActionName, "%s", bindings[i].name);
        if (!CHECK(xrCreateAction(xr->actions, &action, &xr->action[i])) ||
            !CHECK(xrStringToPath(xr->instance, bindings[i].path, &suggested[i].binding))) return false;
        suggested[i].action = xr->action[i];
    }
    XrInteractionProfileSuggestedBinding profile = { .type = XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING,
        .countSuggestedBindings = ACTION_COUNT, .suggestedBindings = suggested };
    if (!CHECK(xrStringToPath(xr->instance, "/interaction_profiles/oculus/touch_controller", &profile.interactionProfile)) ||
        !CHECK(xrSuggestInteractionProfileBindings(xr->instance, &profile))) return false;
    if (touch_plus && CHECK(xrStringToPath(xr->instance, "/interaction_profiles/meta/touch_controller_plus",
                                         &profile.interactionProfile))) {
        CHECK(xrSuggestInteractionProfileBindings(xr->instance, &profile));
    }
    XrSessionActionSetsAttachInfo attach = { .type = XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO,
        .countActionSets = 1, .actionSets = &xr->actions };
    if (!CHECK(xrAttachSessionActionSets(xr->session, &attach))) return false;
    for (int i = 0; i < POSE_COUNT; ++i) {
        XrActionSpaceCreateInfo space = { .type = XR_TYPE_ACTION_SPACE_CREATE_INFO,
            .action = xr->action[RIGHT_GRIP_POSE + i], .poseInActionSpace.orientation.w = 1.0f };
        if (!CHECK(xrCreateActionSpace(xr->session, &space, &xr->hand_spaces[i]))) return false;
    }
    return true;
}

static void sample_actions(OpenBfXr *xr, TouchSample *sample) {
    XrActiveActionSet active = { .actionSet = xr->actions };
    XrActionsSyncInfo sync = { .type = XR_TYPE_ACTIONS_SYNC_INFO,
        .countActiveActionSets = 1, .activeActionSets = &active };
    xr->actions_synced =
        xr->state == XR_SESSION_STATE_FOCUSED && xrSyncActions(xr->session, &sync) == XR_SUCCESS;
    if (!xr->actions_synced) return;
    sample->focused = 1;
    for (int i = 0; i < RIGHT_GRIP_POSE; ++i) {
        XrActionStateGetInfo info = { .type = XR_TYPE_ACTION_STATE_GET_INFO, .action = xr->action[i] };
        if (i <= RIGHT_STICK) {
            XrActionStateVector2f stick = { .type = XR_TYPE_ACTION_STATE_VECTOR2F };
            if (XR_SUCCEEDED(xrGetActionStateVector2f(xr->session, &info, &stick)) && stick.isActive) {
                sample->active_buttons |= 1u << i;
                sample->axes[i * 2] = stick.currentState.x;
                sample->axes[i * 2 + 1] = stick.currentState.y;
            }
        } else if (i <= RIGHT_GRIP) {
            XrActionStateFloat state = { .type = XR_TYPE_ACTION_STATE_FLOAT };
            if (XR_SUCCEEDED(xrGetActionStateFloat(xr->session, &info, &state)) && state.isActive) {
                sample->active_buttons |= 1u << i;
                if (state.currentState >= 0.5f) sample->buttons |= 1u << i;
            }
        } else {
            XrActionStateBoolean state = { .type = XR_TYPE_ACTION_STATE_BOOLEAN };
            if (XR_SUCCEEDED(xrGetActionStateBoolean(xr->session, &info, &state)) && state.isActive) {
                sample->active_buttons |= 1u << i;
                if (state.currentState) sample->buttons |= 1u << i;
                // The runtime's last physical change estimate, not the frame time.
                if (i == Y) sample->y_change_time_ns = state.lastChangeTime;
                if (i == X) sample->x_change_time_ns = state.lastChangeTime;
                if (i == RIGHT_CLICK) sample->r3_change_time_ns = state.lastChangeTime;
            }
        }
    }
}

// Hand bits match TouchHands in rumble.rs. Each hand has its own output action,
// so updating one hand does not replace a pulse playing on the other.
void openbf_xr_haptics(const OpenBfXr *xr, uint32_t hands, float amplitude, int64_t duration_ns) {
    if (!xr->running || xr->state != XR_SESSION_STATE_FOCUSED) return;
    if (duration_ns > 0 && (!xr->frame_open || !xr->actions_synced)) return;
    const XrHapticVibration vibration = {
        .type = XR_TYPE_HAPTIC_VIBRATION,
        .duration = duration_ns,
        .frequency = XR_FREQUENCY_UNSPECIFIED,
        .amplitude = amplitude,
    };
    for (int action = LEFT_HAPTIC; action <= RIGHT_HAPTIC; ++action) {
        if (!(hands & (1u << (action - LEFT_HAPTIC)))) continue;
        const XrHapticActionInfo info = {
            .type = XR_TYPE_HAPTIC_ACTION_INFO, .action = xr->action[action],
        };
        if (duration_ns > 0) {
            CHECK(xrApplyHapticFeedback(xr->session, &info, (const XrHapticBaseHeader *)&vibration));
        } else {
            CHECK(xrStopHapticFeedback(xr->session, &info));
        }
    }
}

void openbf_xr_hands(const OpenBfXr *xr, OpenBfPose out[POSE_COUNT]) {
    if (!xr->frame_open || !xr->actions_synced) return;
    const XrSpaceLocationFlags required =
        XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT |
        XR_SPACE_LOCATION_POSITION_TRACKED_BIT | XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT;
    for (int i = 0; i < POSE_COUNT; ++i) {
        XrActionStateGetInfo info = { .type = XR_TYPE_ACTION_STATE_GET_INFO,
            .action = xr->action[RIGHT_GRIP_POSE + i] };
        XrActionStatePose state = { .type = XR_TYPE_ACTION_STATE_POSE };
        XrSpaceLocation hand = { .type = XR_TYPE_SPACE_LOCATION };
        if (XR_FAILED(xrGetActionStatePose(xr->session, &info, &state)) || !state.isActive ||
            XR_FAILED(xrLocateSpace(xr->hand_spaces[i], xr->local, xr->frame.predictedDisplayTime, &hand)) ||
            (hand.locationFlags & required) != required) continue;
        XrVector3f p = hand.pose.position;
        XrQuaternionf q = hand.pose.orientation;
        out[i] = (OpenBfPose){ .position = { p.x, p.y, p.z },
            .orientation = { q.x, q.y, q.z, q.w }, .tracked = 1 };
    }
}

static bool create_egl(OpenBfXr *xr, EGLConfig *config) {
    xr->display = eglGetDisplay(EGL_DEFAULT_DISPLAY);
    const EGLint attributes[] = { EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8, EGL_NONE };
    EGLint count = 0;
    if (xr->display == EGL_NO_DISPLAY || !eglInitialize(xr->display, NULL, NULL) ||
        !eglBindAPI(EGL_OPENGL_ES_API) ||
        !eglChooseConfig(xr->display, attributes, config, 1, &count) || count != 1) return false;
    const EGLint context[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    const EGLint pbuffer[] = { EGL_WIDTH, 16, EGL_HEIGHT, 16, EGL_NONE };
    xr->context = eglCreateContext(xr->display, *config, EGL_NO_CONTEXT, context);
    xr->pbuffer = eglCreatePbufferSurface(xr->display, *config, pbuffer);
    return xr->context != EGL_NO_CONTEXT && xr->pbuffer != EGL_NO_SURFACE &&
        eglMakeCurrent(xr->display, xr->pbuffer, xr->pbuffer, xr->context);
}

void openbf_xr_destroy(OpenBfXr *xr) {
    if (xr->window) ANativeWindow_release(xr->window);
    // Rust owns the instance and Vulkan handles. Only the fallback Surface
    // creates its session and swapchain here.
    if (!xr->native_vulkan && xr->swapchain) xrDestroySwapchain(xr->swapchain);
    if (xr->view) xrDestroySpace(xr->view);
    if (xr->local) xrDestroySpace(xr->local);
    for (int i = 0; i < POSE_COUNT; ++i)
        if (xr->hand_spaces[i]) xrDestroySpace(xr->hand_spaces[i]);
    if (!xr->native_vulkan && xr->session) xrDestroySession(xr->session);
    if (xr->actions) xrDestroyActionSet(xr->actions);
    if (xr->display != EGL_NO_DISPLAY) {
        eglMakeCurrent(xr->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
        if (xr->pbuffer != EGL_NO_SURFACE) eglDestroySurface(xr->display, xr->pbuffer);
        if (xr->context != EGL_NO_CONTEXT) eglDestroyContext(xr->display, xr->context);
        eglTerminate(xr->display);
    }
    free(xr);
}

static uint32_t min_u32(uint32_t a, uint32_t b) { return a < b ? a : b; }
static uint32_t max_u32(uint32_t a, uint32_t b) { return a > b ? a : b; }

static bool make_surface(OpenBfXr *xr, JNIEnv *env, uint32_t width, uint32_t height) {
    XrAndroidSurfaceSwapchainCreateInfoFB sync = {
        .type = XR_TYPE_ANDROID_SURFACE_SWAPCHAIN_CREATE_INFO_FB,
        .createFlags = XR_ANDROID_SURFACE_SWAPCHAIN_SYNCHRONOUS_BIT_FB,
    };
    XrSwapchainCreateInfo info = { .type = XR_TYPE_SWAPCHAIN_CREATE_INFO,
        .next = xr->synchronous_surface ? &sync : NULL,
        .usageFlags = XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT,
        .width = width, .height = height };
    XrSwapchain swapchain = XR_NULL_HANDLE;
    jobject surface = NULL;
    XrResult result = xr->create_surface(xr->session, &info, &swapchain, &surface);
    if (XR_FAILED(result) && xr->synchronous_surface) {
        __android_log_print(ANDROID_LOG_WARN, "OpenBFXR",
            "Synchronous Android Surface creation failed (%d); retrying original mode", result);
        info.next = NULL;
        xr->synchronous_surface = false;
        result = xr->create_surface(xr->session, &info, &swapchain, &surface);
    }
    if (!ok(result, "xrCreateSwapchainAndroidSurfaceKHR")) return false;
    ANativeWindow *window = surface ? ANativeWindow_fromSurface(env, surface) : NULL;
    if (surface && (*env)->GetObjectRefType(env, surface) == JNILocalRefType) {
        (*env)->DeleteLocalRef(env, surface);
    }
    if (!window) {
        xrDestroySwapchain(swapchain);
        return false;
    }
    xr->swapchain = swapchain;
    xr->window = window;
    xr->width = info.width;
    xr->height = info.height;
    return true;
}

static bool make_compact_surface(OpenBfXr *xr, JNIEnv *env) {
    uint32_t scale = xr->flat_scale;
    if (make_surface(xr, env, scale * SCREEN_ASPECT_WIDTH, scale * SCREEN_ASPECT_HEIGHT)) return true;
    return scale > BASELINE_SCALE && make_surface(xr, env,
        BASELINE_SCALE * SCREEN_ASPECT_WIDTH, BASELINE_SCALE * SCREEN_ASPECT_HEIGHT);
}

static void choose_eye_size(OpenBfXr *xr, XrSystemId system, const XrSystemGraphicsProperties *limits) {
    xr->eye_width = min_u32(TARGET_EYE_WIDTH, limits->maxSwapchainImageWidth / EYE_COUNT);
    xr->eye_height = min_u32(TARGET_EYE_HEIGHT, limits->maxSwapchainImageHeight);
    XrViewConfigurationView eyes[EYE_COUNT];
    for (uint32_t i = 0; i < EYE_COUNT; i++) eyes[i] = (XrViewConfigurationView){ .type = XR_TYPE_VIEW_CONFIGURATION_VIEW };
    uint32_t count = 0;
    if (!CHECK(xrEnumerateViewConfigurationViews(xr->instance, system,
            XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, EYE_COUNT, &count, eyes)) || count != EYE_COUNT) return;
    for (uint32_t i = 0; i < EYE_COUNT; i++) {
        xr->eye_width = min_u32(xr->eye_width, min_u32(eyes[i].maxImageRectWidth, eyes[i].recommendedImageRectWidth));
        xr->eye_height = min_u32(xr->eye_height, min_u32(eyes[i].maxImageRectHeight, eyes[i].recommendedImageRectHeight));
    }
    // Keep each eye evenly centered in its producer buffer, including after a full flip.
    xr->eye_width &= ~1u;
    xr->eye_height &= ~1u;
    __android_log_print(ANDROID_LOG_INFO, "OpenBFXR",
        "OpenXR recommended eyes %ux%u/%ux%u, system max %ux%u, requested eyes %ux%u",
        eyes[0].recommendedImageRectWidth, eyes[0].recommendedImageRectHeight,
        eyes[1].recommendedImageRectWidth, eyes[1].recommendedImageRectHeight,
        limits->maxSwapchainImageWidth, limits->maxSwapchainImageHeight, xr->eye_width, xr->eye_height);
}

static bool configure_atlas(OpenBfXr *xr, XrSystemId system) {
    XrSystemProperties system_props = { .type = XR_TYPE_SYSTEM_PROPERTIES };
    if (!CHECK(xrGetSystemProperties(xr->instance, system, &system_props))) return false;
    const XrSystemGraphicsProperties *limits = &system_props.graphicsProperties;
    uint32_t width_scale = limits->maxSwapchainImageWidth / SCREEN_ASPECT_WIDTH;
    uint32_t height_scale = limits->maxSwapchainImageHeight / SCREEN_ASPECT_HEIGHT;
    xr->flat_scale = min_u32(FLAT_SCALE, min_u32(width_scale, height_scale));
    if (!xr->flat_scale) return false;
    choose_eye_size(xr, system, limits);
    xr->atlas_width = max_u32(xr->flat_scale * SCREEN_ASPECT_WIDTH, xr->eye_width * EYE_COUNT);
    xr->atlas_height = max_u32(xr->flat_scale * SCREEN_ASPECT_HEIGHT, xr->eye_height);
    return true;
}

static bool attach_touch(OpenBfXr *xr) {
    if (!create_actions(xr, xr->touch_plus)) return false;
    XrReferenceSpaceCreateInfo space = { .type = XR_TYPE_REFERENCE_SPACE_CREATE_INFO,
        .referenceSpaceType = XR_REFERENCE_SPACE_TYPE_LOCAL, .poseInReferenceSpace.orientation.w = 1.0f };
    if (!CHECK(xrCreateReferenceSpace(xr->session, &space, &xr->local))) return false;
    space.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_VIEW;
    return CHECK(xrCreateReferenceSpace(xr->session, &space, &xr->view));
}

static bool initialize_surface(OpenBfXr *xr, JNIEnv *env, XrSystemId system) {
    PFN_xrGetOpenGLESGraphicsRequirementsKHR requirements;
    XrGraphicsRequirementsOpenGLESKHR versions = { .type = XR_TYPE_GRAPHICS_REQUIREMENTS_OPENGL_ES_KHR };
    if (!PROC(xr->instance, xrGetOpenGLESGraphicsRequirementsKHR, requirements) ||
        !CHECK(requirements(xr->instance, system, &versions))) return false;
    EGLConfig config = NULL;
    if (!create_egl(xr, &config)) {
        __android_log_print(ANDROID_LOG_ERROR, "OpenBFXR", "EGL initialization: 0x%x", eglGetError());
        return false;
    }
    XrGraphicsBindingOpenGLESAndroidKHR graphics = { .type = XR_TYPE_GRAPHICS_BINDING_OPENGL_ES_ANDROID_KHR,
        .display = xr->display, .config = config, .context = xr->context };
    XrSessionCreateInfo session = { .type = XR_TYPE_SESSION_CREATE_INFO, .next = &graphics, .systemId = system };
    if (!CHECK(xrCreateSession(xr->instance, &session, &xr->session)) || !attach_touch(xr) ||
        !PROC(xr->instance, xrCreateSwapchainAndroidSurfaceKHR, xr->create_surface)) return false;
    const bool larger = xr->atlas_width != xr->flat_scale * SCREEN_ASPECT_WIDTH ||
        xr->atlas_height != xr->flat_scale * SCREEN_ASPECT_HEIGHT;
    if (!(larger && make_surface(xr, env, xr->atlas_width, xr->atlas_height))) {
        if (!make_compact_surface(xr, env)) return false;
    }
    __android_log_print(ANDROID_LOG_INFO, "OpenBFXR",
        "OpenXR Touch and Android Surface ready: %ux%u, Touch Plus profile=%d, quad vertical flip=%d, synchronous=%d",
        xr->width, xr->height, xr->touch_plus, xr->flip_vertical, xr->synchronous_surface);
    return true;
}

OpenBfXr *openbf_xr_create(JavaVM *vm, XrInstance instance, XrSystemId system,
        bool vulkan, bool touch_plus, bool flip, bool synchronous, bool capture_mask) {
    JNIEnv *env;
    if (!vm || !instance || (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) != JNI_OK) return NULL;
    OpenBfXr *xr = calloc(1, sizeof *xr);
    if (!xr) return NULL;
    xr->vm = vm;
    xr->instance = instance;
    xr->native_vulkan = vulkan;
    xr->touch_plus = touch_plus;
    xr->flip_vertical = flip;
    xr->synchronous_surface = synchronous;
    if (capture_mask && !PROC(instance, xrGetVisibilityMaskKHR, xr->get_visibility_mask)) {
        xr->get_visibility_mask = NULL;
    }
    if (configure_atlas(xr, system)) {
        if (vulkan) {
            xr->width = xr->atlas_width;
            xr->height = xr->atlas_height;
            return xr;
        }
        if (initialize_surface(xr, env, system)) return xr;
    }
    openbf_xr_destroy(xr);
    return NULL;
}

bool openbf_xr_bind_vulkan(OpenBfXr *xr, XrSession session, XrSwapchain swapchain) {
    xr->session = session;
    xr->swapchain = swapchain;
    if (!attach_touch(xr)) return false;
    __android_log_print(ANDROID_LOG_INFO, "OpenBFXR",
        "OpenXR native Vulkan swapchain ready: %ux%u, Touch Plus profile=%d",
        xr->width, xr->height, xr->touch_plus);
    return true;
}

bool openbf_xr_vulkan_acquire(OpenBfXr *xr, uint32_t *index) {
    XrSwapchainImageAcquireInfo acquire = { .type = XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO };
    XrSwapchainImageWaitInfo wait = { .type = XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,
        .timeout = XR_INFINITE_DURATION };
    if (!xr->frame_open || xr->native_failed) return false;
    if (CHECK(xrAcquireSwapchainImage(xr->swapchain, &acquire, index))) {
        XrResult result = xrWaitSwapchainImage(xr->swapchain, &wait);
        if (result == XR_SUCCESS || result == XR_SESSION_LOSS_PENDING) {
            xr->native_image = *index;
            return true;
        }
        __android_log_print(ANDROID_LOG_ERROR, "OpenBFXR", "xrWaitSwapchainImage: %d", result);
    }
    xr->native_failed = true;
    return false;
}

bool openbf_xr_vulkan_release(OpenBfXr *xr) {
    XrSwapchainImageReleaseInfo release = { .type = XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO };
    xr->native_failed = !CHECK(xrReleaseSwapchainImage(xr->swapchain, &release));
    return !xr->native_failed;
}

static XrRect2Di flat_rect(const OpenBfXr *xr) {
    uint32_t scale = min_u32(xr->flat_scale, min_u32(xr->width / SCREEN_ASPECT_WIDTH, xr->height / SCREEN_ASPECT_HEIGHT));
    uint32_t width = scale * SCREEN_ASPECT_WIDTH, height = scale * SCREEN_ASPECT_HEIGHT;
    // Centering preserves the crop when a compositor flips the full buffer vertically.
    return (XrRect2Di){ .offset = { (int32_t)((xr->width - width) / 2), (int32_t)((xr->height - height) / 2) },
        .extent = { (int32_t)width, (int32_t)height } };
}

ANativeWindow *openbf_xr_window(const OpenBfXr *xr, uint32_t size[2], uint32_t mono[4]) {
    size[0] = xr->width;
    size[1] = xr->height;
    XrRect2Di rect = flat_rect(xr);
    mono[0] = (uint32_t)rect.offset.x;
    mono[1] = (uint32_t)rect.offset.y;
    mono[2] = (uint32_t)rect.extent.width;
    mono[3] = (uint32_t)rect.extent.height;
    return xr->window;
}

// Called only after the initial Vulkan renderer failed and released all Surface handles.
int openbf_xr_shrink_surface(OpenBfXr *xr) {
    XrRect2Di mono = flat_rect(xr);
    if (xr->frame_open || (xr->width == (uint32_t)mono.extent.width &&
        xr->height == (uint32_t)mono.extent.height)) return 0;
    JNIEnv *env;
    if ((*xr->vm)->GetEnv(xr->vm, (void **)&env, JNI_VERSION_1_6) != JNI_OK) return 0;
    ANativeWindow_release(xr->window);
    xrDestroySwapchain(xr->swapchain);
    xr->window = NULL;
    xr->swapchain = XR_NULL_HANDLE;
    if (!make_compact_surface(xr, env)) return 0;
    __android_log_print(ANDROID_LOG_WARN, "OpenBFXR", "Retried with compact Android Surface %ux%u", xr->width, xr->height);
    return 1;
}

static void log_profile(OpenBfXr *xr, const char *hand) {
    XrPath user;
    XrInteractionProfileState profile = { .type = XR_TYPE_INTERACTION_PROFILE_STATE };
    if (XR_FAILED(xrStringToPath(xr->instance, hand, &user)) ||
        XR_FAILED(xrGetCurrentInteractionProfile(xr->session, user, &profile)) ||
        profile.interactionProfile == XR_NULL_PATH) return;
    char name[XR_MAX_PATH_LENGTH];
    uint32_t size;
    if (XR_SUCCEEDED(xrPathToString(xr->instance, profile.interactionProfile, sizeof name, &size, name))) {
        __android_log_print(ANDROID_LOG_INFO, "OpenBFXR", "%s: %s", hand, name);
    }
}

// Returns -1 when the activity should close, 0 when the session is idle.
int openbf_xr_poll(OpenBfXr *xr) {
    XrResult result;
    XrEventDataBuffer event = { .type = XR_TYPE_EVENT_DATA_BUFFER };
    while ((result = xrPollEvent(xr->instance, &event)) == XR_SUCCESS) {
        if (event.type == XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) return -1;
        if (event.type == XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING) {
            const XrEventDataReferenceSpaceChangePending *change = (const XrEventDataReferenceSpaceChangePending *)&event;
            if (change->referenceSpaceType == XR_REFERENCE_SPACE_TYPE_LOCAL) xr->local_change_at = change->changeTime;
        }
        if (event.type == XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED) {
            log_profile(xr, "/user/hand/left");
            log_profile(xr, "/user/hand/right");
        }
        if (xr->get_visibility_mask && event.type == XR_TYPE_EVENT_DATA_VISIBILITY_MASK_CHANGED_KHR) {
            const XrEventDataVisibilityMaskChangedKHR *change = (const XrEventDataVisibilityMaskChangedKHR *)&event;
            if (change->session == xr->session && change->viewConfigurationType == XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO &&
                change->viewIndex < EYE_COUNT) {
                xr->visibility_pending |= 1u << change->viewIndex;
            }
        }
        if (event.type == XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
            const XrEventDataSessionStateChanged *change = (const XrEventDataSessionStateChanged *)&event;
            xr->state = change->state;
            if (xr->state == XR_SESSION_STATE_READY && !xr->running) {
                XrSessionBeginInfo begin = { .type = XR_TYPE_SESSION_BEGIN_INFO,
                    .primaryViewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO };
                if (!CHECK(xrBeginSession(xr->session, &begin))) return -1;
                xr->last_view_flags = UINT64_MAX;
                if (xr->get_visibility_mask) xr->visibility_pending = (1u << EYE_COUNT) - 1u;
                xr->running = true;
            } else if (xr->state == XR_SESSION_STATE_STOPPING && xr->running) {
                xr->running = false;
                xr->positioned = false;
                xr->tracking_epoch++;
                xr->last_submission = SUBMIT_NONE;
                if (!CHECK(xrEndSession(xr->session))) return -1;
            } else if (xr->state == XR_SESSION_STATE_EXITING || xr->state == XR_SESSION_STATE_LOSS_PENDING) {
                return -1;
            }
        }
        event = (XrEventDataBuffer){ .type = XR_TYPE_EVENT_DATA_BUFFER };
    }
    return CHECK(result) ? xr->running : -1;
}

// 2 = draw into the Android Surface, 1 = only finish the XR frame.
int openbf_xr_begin(OpenBfXr *xr, TouchSample *sample) {
    int running = openbf_xr_poll(xr);
    if (running <= 0) return running;
    if (xr->native_failed) return -1;
    XrFrameWaitInfo wait = { .type = XR_TYPE_FRAME_WAIT_INFO };
    XrFrameBeginInfo begin = { .type = XR_TYPE_FRAME_BEGIN_INFO };
    xr->frame = (XrFrameState){ .type = XR_TYPE_FRAME_STATE };
    if (!CHECK(xrWaitFrame(xr->session, &wait, &xr->frame)) ||
        !CHECK(xrBeginFrame(xr->session, &begin))) return -1;
    xr->frame_open = true;
    xr->views_valid = false;
    if (xr->local_change_at && xr->frame.predictedDisplayTime >= xr->local_change_at) {
        xr->positioned = false;
        xr->tracking_epoch++;
        xr->local_change_at = 0;
    }
    sample_actions(xr, sample);
    bool visible = xr->state == XR_SESSION_STATE_VISIBLE || xr->state == XR_SESSION_STATE_FOCUSED;
    return visible && xr->frame.shouldRender ? 2 : 1;
}

static XrRect2Di eye_rect(const OpenBfXr *xr, uint32_t eye) {
    uint32_t width = min_u32(xr->eye_width, xr->width / EYE_COUNT);
    uint32_t height = min_u32(xr->eye_height, xr->height);
    uint32_t x = (xr->width - width * EYE_COUNT) / 2 + eye * width;
    uint32_t y = (xr->height - height) / 2;
    return (XrRect2Di){ .offset = { (int32_t)x, (int32_t)y }, .extent = { (int32_t)width, (int32_t)height } };
}

uint32_t openbf_xr_tracking_epoch(const OpenBfXr *xr) {
    return xr->tracking_epoch;
}

int openbf_xr_views(OpenBfXr *xr, OpenBfView out[EYE_COUNT]) {
    if (!xr->frame_open || !xr->frame.shouldRender || xr->projection_rejected || !xr->eye_width || !xr->eye_height) return 0;
    if (!xr->views_valid) {
        XrViewLocateInfo locate = { .type = XR_TYPE_VIEW_LOCATE_INFO,
            .viewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
            .space = xr->local, .displayTime = xr->frame.predictedDisplayTime };
        XrViewState state = { .type = XR_TYPE_VIEW_STATE };
        uint32_t count = 0;
        for (uint32_t i = 0; i < EYE_COUNT; ++i) xr->eyes[i] = (XrView){ .type = XR_TYPE_VIEW };
        if (!CHECK(xrLocateViews(xr->session, &locate, &state, EYE_COUNT, &count, xr->eyes))) return 0;
        if (state.viewStateFlags != xr->last_view_flags) {
            __android_log_print(ANDROID_LOG_INFO, "OpenBFXR", "OpenXR view tracking flags=0x%llx",
                (unsigned long long)state.viewStateFlags);
            xr->last_view_flags = state.viewStateFlags;
        }
        const XrViewStateFlags valid = XR_VIEW_STATE_POSITION_VALID_BIT | XR_VIEW_STATE_ORIENTATION_VALID_BIT;
        if (count != EYE_COUNT || (state.viewStateFlags & valid) != valid) return 0;
        xr->views_valid = true;
    }
    for (uint32_t i = 0; i < EYE_COUNT; i++) {
        XrView eye = xr->eyes[i];
        XrVector3f p = eye.pose.position;
        XrQuaternionf q = eye.pose.orientation;
        XrRect2Di rect = eye_rect(xr, i);
        out[i] = (OpenBfView){ .position = { p.x, p.y, p.z },
            .orientation = { q.x, q.y, q.z, q.w },
            .fov = { eye.fov.angleLeft, eye.fov.angleRight, eye.fov.angleUp, eye.fov.angleDown },
            .rect = { (uint32_t)rect.offset.x, (uint32_t)rect.offset.y,
                (uint32_t)rect.extent.width, (uint32_t)rect.extent.height } };
    }
    return 1;
}

static const XrExtent2Df FLAT_PANEL_SIZE = { 2.4f, 1.35f };

static void position_screen(OpenBfXr *xr) {
    XrSpaceLocation head = { .type = XR_TYPE_SPACE_LOCATION };
    XrSpaceLocationFlags required = XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    if (!XR_SUCCEEDED(xrLocateSpace(xr->view, xr->local, xr->frame.predictedDisplayTime, &head)) ||
        (head.locationFlags & required) != required) return;
    XrQuaternionf q = head.pose.orientation;
    float forward_x = -2.0f * (q.x * q.z + q.w * q.y);
    float forward_z = 2.0f * (q.x * q.x + q.y * q.y) - 1.0f;
    float yaw = atan2f(-forward_x, -forward_z);
    xr->screen.orientation = (XrQuaternionf){ .y = sinf(yaw * 0.5f), .w = cosf(yaw * 0.5f) };
    xr->screen.position = head.pose.position;
    xr->screen.position.x -= sinf(yaw) * 2.2f;
    xr->screen.position.z -= cosf(yaw) * 2.2f;
    xr->positioned = true;
}

// Report the same LOCAL pose and extent that SUBMIT_FLAT gives the compositor.
int openbf_xr_panel(OpenBfXr *xr, OpenBfPose *out, float extent[2]) {
    if (!xr->frame_open || !xr->frame.shouldRender || !xr->actions_synced) return 0;
    if (!xr->positioned) position_screen(xr);
    if (!xr->positioned) return 0;
    XrVector3f p = xr->screen.position;
    XrQuaternionf q = xr->screen.orientation;
    *out = (OpenBfPose){ .position = { p.x, p.y, p.z },
        .orientation = { q.x, q.y, q.z, q.w }, .tracked = 1 };
    extent[0] = FLAT_PANEL_SIZE.width;
    extent[1] = FLAT_PANEL_SIZE.height;
    return 1;
}

static bool write_visibility_mask(uint32_t eye, XrTime time, const XrCompositionLayerProjectionView *view,
                                  const XrVisibilityMaskKHR *mask) {
    const char *dir = getenv("OPENBF_XR_VISIBILITY_MASK_DIR");
    if (!dir || !*dir) return false;
    long pid = (long)getpid();
    char path[PATH_MAX];
    int length = snprintf(path, sizeof path, "%s/openbf-visibility-mask-%ld-%u.txt", dir, pid, eye);
    if (length < 0 || (size_t)length >= sizeof path) return false;
    char temporary[PATH_MAX];
    length = snprintf(temporary, sizeof temporary, "%s.tmp", path);
    if (length < 0 || (size_t)length >= sizeof temporary) return false;
    FILE *file = fopen(temporary, "w");
    if (!file) return false;

    XrRect2Di rect = view->subImage.imageRect;
    XrFovf fov = view->fov;
    fprintf(file, "openbf-visibility-mask 1\n%u %ld %lld %d %d %d %d\n%a %a %a %a\n%u %u\n",
        eye, pid, (long long)time, rect.offset.x, rect.offset.y, rect.extent.width, rect.extent.height,
        fov.angleLeft, fov.angleRight, fov.angleUp, fov.angleDown, mask->vertexCountOutput, mask->indexCountOutput);
    for (uint32_t i = 0; i < mask->vertexCountOutput; i++) {
        fprintf(file, "%a %a\n", mask->vertices[i].x, mask->vertices[i].y);
    }
    for (uint32_t i = 0; i < mask->indexCountOutput; i += 3) {
        fprintf(file, "%u %u %u\n", mask->indices[i], mask->indices[i + 1], mask->indices[i + 2]);
    }
    bool written = !ferror(file);
    if (fclose(file) != 0) written = false;
    if (!written || rename(temporary, path) != 0) {
        remove(temporary);
        return false;
    }
    __android_log_print(ANDROID_LOG_INFO, "OpenBFXR", "OpenXR visibility mask eye %u time %lld: %u vertices, %u indices, %s",
        eye, (long long)time, mask->vertexCountOutput, mask->indexCountOutput, path);
    return true;
}

static bool capture_visibility_mask(OpenBfXr *xr, uint32_t eye, const XrCompositionLayerProjectionView *view) {
    for (unsigned attempt = 0; attempt < 2; attempt++) {
        XrVisibilityMaskKHR mask = { .type = XR_TYPE_VISIBILITY_MASK_KHR };
        XrResult result = xr->get_visibility_mask(xr->session, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
            eye, XR_VISIBILITY_MASK_TYPE_HIDDEN_TRIANGLE_MESH_KHR, &mask);
        if (!ok(result, "xrGetVisibilityMaskKHR counts")) return false;
        if (mask.vertexCountOutput == 0 && mask.indexCountOutput == 0) {
            return write_visibility_mask(eye, xr->frame.predictedDisplayTime, view, &mask);
        }
        // Bound allocations for an optional diagnostic, including on a faulty runtime.
        if (!mask.vertexCountOutput || !mask.indexCountOutput || mask.indexCountOutput % 3 ||
            mask.vertexCountOutput > 65536 || mask.indexCountOutput > 262144) return false;
        mask.vertexCapacityInput = mask.vertexCountOutput;
        mask.indexCapacityInput = mask.indexCountOutput;
        mask.vertices = malloc(mask.vertexCapacityInput * sizeof *mask.vertices);
        mask.indices = malloc(mask.indexCapacityInput * sizeof *mask.indices);
        bool saved = false;
        if (mask.vertices && mask.indices) {
            result = xr->get_visibility_mask(xr->session, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
                eye, XR_VISIBILITY_MASK_TYPE_HIDDEN_TRIANGLE_MESH_KHR, &mask);
            if (result != XR_ERROR_SIZE_INSUFFICIENT && ok(result, "xrGetVisibilityMaskKHR mesh") &&
                mask.vertexCountOutput <= mask.vertexCapacityInput && mask.indexCountOutput <= mask.indexCapacityInput &&
                (mask.vertexCountOutput == 0) == (mask.indexCountOutput == 0) && mask.indexCountOutput % 3 == 0) {
                saved = write_visibility_mask(eye, xr->frame.predictedDisplayTime, view, &mask);
            }
        }
        free(mask.vertices);
        free(mask.indices);
        if (result != XR_ERROR_SIZE_INSUFFICIENT) return saved;
    }
    return false;
}

void openbf_xr_end(OpenBfXr *xr, uint32_t submission) {
    if (!xr->frame_open) return;
    xr->frame_open = false;
    // Horizon's Android Surface compositor interprets Vulkan's top row as the bottom.
    XrCompositionLayerImageLayoutFB image_layout = { .type = XR_TYPE_COMPOSITION_LAYER_IMAGE_LAYOUT_FB,
        .flags = XR_COMPOSITION_LAYER_IMAGE_LAYOUT_VERTICAL_FLIP_BIT_FB };
    XrCompositionLayerQuad quad = { .type = XR_TYPE_COMPOSITION_LAYER_QUAD,
        .next = xr->flip_vertical ? &image_layout : NULL,
        .space = xr->local, .eyeVisibility = XR_EYE_VISIBILITY_BOTH,
        .subImage = { .swapchain = xr->swapchain, .imageRect = flat_rect(xr) },
        .size = FLAT_PANEL_SIZE };
    XrCompositionLayerProjectionView eyes[EYE_COUNT];
    XrCompositionLayerProjection projection = { .type = XR_TYPE_COMPOSITION_LAYER_PROJECTION,
        .next = xr->flip_vertical ? &image_layout : NULL,
        .space = xr->local, .viewCount = EYE_COUNT, .views = eyes };
    const XrCompositionLayerBaseHeader *layer = NULL;
    if (submission == SUBMIT_FLAT) {
        if (!xr->positioned) position_screen(xr);
        quad.pose = xr->screen;
        if (xr->positioned) layer = (const XrCompositionLayerBaseHeader *)&quad;
    } else if (submission == SUBMIT_STEREO && xr->views_valid && !xr->projection_rejected) {
        for (uint32_t i = 0; i < EYE_COUNT; i++) {
            eyes[i] = (XrCompositionLayerProjectionView){ .type = XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,
                .pose = xr->eyes[i].pose, .fov = xr->eyes[i].fov,
                .subImage = { .swapchain = xr->swapchain, .imageRect = eye_rect(xr, i) } };
        }
        layer = (const XrCompositionLayerBaseHeader *)&projection;
    }
    XrFrameEndInfo frame = { .type = XR_TYPE_FRAME_END_INFO,
        .displayTime = xr->frame.predictedDisplayTime, .environmentBlendMode = XR_ENVIRONMENT_BLEND_MODE_OPAQUE,
        .layerCount = layer ? 1 : 0, .layers = layer ? &layer : NULL };
    XrResult result = xrEndFrame(xr->session, &frame);
    if (!ok(result, "xrEndFrame")) {
        if (layer == (const XrCompositionLayerBaseHeader *)&projection &&
            result != XR_ERROR_SESSION_LOST && result != XR_ERROR_INSTANCE_LOST) {
            xr->projection_rejected = true;
            __android_log_print(ANDROID_LOG_WARN, "OpenBFXR", "Stereo projection rejected (%d); returning to flat output", result);
        }
        return;
    }
    if (result == XR_SUCCESS && xr->visibility_pending && layer == (const XrCompositionLayerBaseHeader *)&projection) {
        uint32_t pending = xr->visibility_pending;
        xr->visibility_pending = 0;
        for (uint32_t i = 0; i < EYE_COUNT; i++) {
            if ((pending & (1u << i)) && !capture_visibility_mask(xr, i, &eyes[i])) {
                __android_log_print(ANDROID_LOG_WARN, "OpenBFXR", "OpenXR visibility mask capture failed for eye %u", i);
            }
        }
    }
    if (!layer || submission == xr->last_submission) return;
    xr->last_submission = submission;
    if (xr->native_vulkan) {
        __android_log_print(ANDROID_LOG_INFO, "OpenBFXR",
            "OpenXR Vulkan image %u submitted at predicted time %lld for layer %u",
            xr->native_image, (long long)xr->frame.predictedDisplayTime, submission);
    }
    if (submission == SUBMIT_STEREO) {
        XrRect2Di left = eyes[0].subImage.imageRect, right = eyes[1].subImage.imageRect;
        XrVector3f l = xr->eyes[0].pose.position, r = xr->eyes[1].pose.position;
        float ipd = hypotf(hypotf(l.x - r.x, l.y - r.y), l.z - r.z);
        __android_log_print(ANDROID_LOG_INFO, "OpenBFXR",
            "Submitted OpenBF stereo projection: left (%d,%d) %dx%d, right (%d,%d) %dx%d, IPD %.1f mm",
            left.offset.x, left.offset.y, left.extent.width, left.extent.height,
            right.offset.x, right.offset.y, right.extent.width, right.extent.height, ipd * 1000.0f);
    } else {
        XrRect2Di rect = quad.subImage.imageRect;
        __android_log_print(ANDROID_LOG_INFO, "OpenBFXR", "Submitted OpenBF flat quad: (%d,%d) %dx%d in %ux%u",
            rect.offset.x, rect.offset.y, rect.extent.width, rect.extent.height, xr->width, xr->height);
    }
}

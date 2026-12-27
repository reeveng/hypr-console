// Hyprland's inline globals must resolve to the compositor's instances.
#pragma GCC visibility push(default)
#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/pointer/PointerManager.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#pragma GCC visibility pop
#include <hyprutils/utils/ScopeGuard.hpp>

#include <algorithm>
#include <bit>
#include <cerrno>
#include <cmath>
#include <cstdlib>
#include <limits>
#include <memory>
#include <optional>
#include <spawn.h>
#include <stdexcept>
#include <string>
#include <string_view>
#include <sys/socket.h>
#include <unistd.h>
#include <utility>
#include <vector>

namespace {
using Pointer::CPointerManager;

static_assert(std::endian::native == std::endian::little && sizeof(double) == 8 && std::numeric_limits<double>::is_iec559);

struct Motion {
    double horizontal = 0.0;
    double vertical = 0.0;
    double distance = 0.0;
};

static_assert(sizeof(Motion) == 3 * sizeof(double));

// Hyprland can give a newly mapped panel pointer focus along with keyboard
// focus even when the pointer is still over the bar's reserved space.
void refreshBarHover(const PHLLS& opened) {
    if (!opened || opened->m_interactivity != ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_ON_DEMAND)
        return;
    if (g_pSeatManager->m_state.pointerFocus.lock() != opened->resource())
        return;
    const auto monitor = opened->m_monitor.lock();
    const auto position = Pointer::mgr()->position();
    if (!monitor || opened->m_geometry.containsPoint(position))
        return;

    for (const auto& reference : monitor->m_layerSurfaceLayers[ZWLR_LAYER_SHELL_V1_LAYER_TOP]) {
        const auto bar = reference.lock();
        if (bar && bar->m_mapped && bar->m_namespace == "console-bar" &&
            bar->m_geometry.containsPoint(position)) {
            g_pInputManager->simulateMouseMovement();
            return;
        }
    }
}

// The Rust worker owns the gesture and animation policy. A local socketpair
// keeps its request/reply channel private to the session and avoids blocking
// the compositor. The worker exits when the plugin closes its end.
int startWorker() {
    const auto* worker = std::getenv("CONSOLE_CURSOR_WORKER");
    if (!worker || worker[0] != '/')
        throw std::runtime_error("console-cursor is missing its worker executable");
    int sockets[2];
    if (socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, sockets) != 0)
        throw std::runtime_error("console-cursor could not open its worker socket");

    posix_spawn_file_actions_t actions;
    auto status = posix_spawn_file_actions_init(&actions);
    if (status == 0) {
        status = posix_spawn_file_actions_adddup2(&actions, sockets[1], STDIN_FILENO);
        if (status == 0) {
            pid_t child;
            char command[] = "cursor-effect";
            char* arguments[] = {const_cast<char*>(worker), command, nullptr};
            status = posix_spawn(&child, worker, &actions, nullptr, arguments, environ);
        }
        posix_spawn_file_actions_destroy(&actions);
    }
    close(sockets[1]);
    if (status != 0) {
        close(sockets[0]);
        throw std::runtime_error("console-cursor could not start its worker");
    }
    return sockets[0];
}

class CursorEffect {
public:
    CursorEffect() {
        if (!g_pCompositor || !g_pCompositor->m_wlEventLoop)
            throw std::runtime_error("console-cursor needs a running compositor");
        lastPosition = Pointer::mgr()->position();
        worker = startWorker();
        source = wl_event_loop_add_fd(g_pCompositor->m_wlEventLoop, worker, WL_EVENT_READABLE,
                                      [](int, uint32_t events, void* data) {
            auto& effect = *static_cast<CursorEffect*>(data);
            effect.receive(events);
            return 0;
        }, this);
        if (!source) {
            stop();
            throw std::runtime_error("console-cursor could not watch its worker socket");
        }
        try {
            layerOpened = Event::bus()->m_events.layer.opened.listen(refreshBarHover);
            motion = Event::bus()->m_events.input.mouse.move.listen([this](const Vector2D&, Event::SCallbackInfo&) {
                const auto current = Pointer::mgr()->position();
                const auto delta = current - lastPosition;
                lastPosition = current;
                if (g_pInputManager->m_lastInputMouse)
                    move(delta);
            });
        } catch (...) {
            stop();
            throw;
        }
    }

    ~CursorEffect() { stop(); }

    double scale() const { return factor; }

private:
    void move(const Vector2D& delta) {
        const auto distance = delta.size();
        if (worker < 0 || !std::isfinite(distance) || distance <= 0.0)
            return;
        travelled.horizontal += delta.x;
        travelled.vertical += delta.y;
        travelled.distance += distance;
        flushMotion();
        if (factor > 1.0)
            damage();
    }

    void flushMotion() {
        if (worker < 0 || travelled.distance == 0.0)
            return;
        const auto sent = send(worker, &travelled, sizeof(travelled), MSG_DONTWAIT | MSG_NOSIGNAL);
        if (sent == static_cast<ssize_t>(sizeof(travelled))) {
            travelled = {};
            wl_event_source_fd_update(source, WL_EVENT_READABLE);
        } else if (sent < 0 && (errno == EAGAIN || errno == EINTR)) {
            wl_event_source_fd_update(source, WL_EVENT_READABLE | WL_EVENT_WRITABLE);
        } else {
            stop();
        }
    }

    void receive(uint32_t events) {
        if (events & (WL_EVENT_HANGUP | WL_EVENT_ERROR)) {
            stop();
            return;
        }
        if (events & WL_EVENT_READABLE) {
            double sample;
            const auto received = recv(worker, &sample, sizeof(sample), MSG_DONTWAIT);
            if (received == static_cast<ssize_t>(sizeof(sample)) && sample >= 1.0 && sample <= 2.5)
                update(sample);
            else if (received >= 0 || (errno != EAGAIN && errno != EINTR)) {
                stop();
                return;
            }
        }
        if (events & WL_EVENT_WRITABLE)
            flushMotion();
    }

    void stop() {
        if (source) {
            wl_event_source_remove(source);
            source = nullptr;
        }
        if (worker >= 0) {
            close(worker);
            worker = -1;
        }
        update(1.0);
    }

    void update(double next) {
        factor = next;
        if (factor > 1.0) {
            for (const auto& monitor : State::monitorState()->monitors()) {
                if (!monitor->m_enabled || !monitor->m_output || monitor->isMirror())
                    continue;
                if (std::ranges::find(lockedMonitors, PHLMONITORREF{monitor}) == lockedMonitors.end()) {
                    lockedMonitors.emplace_back(monitor);
                    Pointer::mgr()->lockSoftwareForMonitor(monitor);
                }
            }
            damage();
        } else {
            damage();
            releaseSoftwareCursors();
        }
    }

    void damage() {
        auto previous = std::exchange(damagedBoxes, CRegion{});
        if (factor > 1.0 && Pointer::mgr()->hasCursor()) {
            auto& pointer = *Pointer::mgr();
            const auto position = pointer.position();
            for (const auto& reference : lockedMonitors) {
                const auto monitor = reference.lock();
                if (!monitor || !monitor->m_enabled || !monitor->m_output)
                    continue;
                const auto box = pointer.getCursorBoxLogicalForMonitor(monitor).translate(monitor->m_position);
                const auto scaled = CBox{position + (box.pos() - position) * factor, box.size() * factor}.expand(2);
                damagedBoxes.add(scaled.intersection(monitor->logicalBox()));
            }
        }
        for (const auto& rect : previous.add(damagedBoxes).getRects())
            g_pHyprRenderer->damageBox(CBox{rect.x1, rect.y1, rect.x2 - rect.x1, rect.y2 - rect.y1});
    }

    void releaseSoftwareCursors() {
        for (const auto& reference : lockedMonitors) {
            if (const auto monitor = reference.lock())
                Pointer::mgr()->unlockSoftwareForMonitor(monitor);
        }
        lockedMonitors.clear();
    }

    wl_event_source* source = nullptr;
    CHyprSignalListener layerOpened;
    CHyprSignalListener motion;
    Vector2D lastPosition;
    std::vector<PHLMONITORREF> lockedMonitors;
    CRegion damagedBoxes;
    int worker = -1;
    Motion travelled;
    double factor = 1.0;
};

std::unique_ptr<CursorEffect> effect;
CFunctionHook* renderHook = nullptr;

// Hyprland 0.57 adds a render context and tracks separate cursor images per output scale.
#if __has_include(<hyprland/src/pointer/PointerTransformer.hpp>)
#define CURSOR_RENDER_CONTEXT Render::CRenderContext& context,
#define CURSOR_RENDER_CONTEXT_ARG context,
#else
#define CURSOR_RENDER_CONTEXT
#define CURSOR_RENDER_CONTEXT_ARG
#endif

void renderCursor(CPointerManager* pointer, CURSOR_RENDER_CONTEXT PHLMONITOR monitor,
                  const Time::steady_tp& now, CRegion& damage, std::optional<Vector2D> overridePosition,
                  bool screencopy, bool forceRender) {
    const auto original = reinterpret_cast<decltype(&renderCursor)>(renderHook->m_original);
    const auto factor = effect ? effect->scale() : 1.0;
    if (factor <= 1.0 || !pointer->hasCursor()) {
        original(pointer, CURSOR_RENDER_CONTEXT_ARG monitor, now, damage, overridePosition, screencopy, forceRender);
        return;
    }

    // Change the box for this draw only. The compositor still owns the texture,
    // cursor shape, clipping, surface feedback and output transform.
    auto state = pointer->stateFor(monitor);
    const auto normal = state->box;
#if __has_include(<hyprland/src/pointer/PointerTransformer.hpp>)
    const auto& image = pointer->cursorImageForMonitor(monitor);
#else
    const auto& image = pointer->currentCursorImage();
#endif
    const auto anchor = overridePosition.value_or(normal.pos() + image.hotspot);
    const auto size = overridePosition ? image.size / image.scale : normal.size();
    state->box = CBox{anchor - image.hotspot * factor, size * factor};
    const Hyprutils::Utils::CScopeGuard restore([&] { state->box = normal; });
    original(pointer, CURSOR_RENDER_CONTEXT_ARG monitor, now, damage, std::nullopt, screencopy, forceRender);
}

CFunctionHook* hook(HANDLE handle, const std::string& symbol, std::string_view method, const void* replacement) {
    const auto matches = HyprlandAPI::findFunctionsByName(handle, symbol);
    for (const auto& match : matches) {
        if (match.demangled.starts_with(method))
            return HyprlandAPI::createFunctionHook(handle, match.address, replacement);
    }
    throw std::runtime_error("console-cursor could not find " + symbol);
}
}

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    if (std::string_view{__hyprland_api_get_hash()} != __hyprland_api_get_client_hash())
        throw std::runtime_error("console-cursor was built for a different Hyprland ABI");

    renderHook = hook(handle, "renderSoftwareCursorsFor", "Pointer::CPointerManager::renderSoftwareCursorsFor(",
                      reinterpret_cast<const void*>(&renderCursor));
    effect = std::make_unique<CursorEffect>();
    if (!renderHook || !renderHook->hook()) {
        effect.reset();
        throw std::runtime_error("console-cursor could not hook pointer rendering");
    }
    return {"console-cursor", "Magnify the cursor during fast pointer motion", "Console", "1"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    effect.reset();
}

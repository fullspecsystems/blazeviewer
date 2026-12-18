// Windows.Graphics.Capture -> FP16 scRGB -> linear float samples.
// Build from a Visual Studio developer prompt. No desktop-wide capture.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_6.h>
#include <DirectXPackedVector.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <fcntl.h>
#include <io.h>
#include <cstdio>
#include <stdexcept>
#include <vector>

using namespace winrt;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;

struct Target {
    DWORD pid;
    HWND window = nullptr;
    long long area = 0;
};

static BOOL CALLBACK consider(HWND hwnd, LPARAM param) {
    auto &t = *reinterpret_cast<Target *>(param);
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    RECT r;
    if (pid == t.pid && IsWindowVisible(hwnd) && !IsIconic(hwnd) && GetClientRect(hwnd, &r)) {
        auto area = static_cast<long long>(r.right) * r.bottom;
        if (area > t.area) {
            t.window = hwnd;
            t.area = area;
        }
    }
    return TRUE;
}

// Windows' "SDR content brightness" for the output named \\.\DISPLAYn, in nits.
static float sdr_white_nits(const wchar_t *gdi_name) {
    UINT32 np = 0, nm = 0;
    if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &np, &nm) != ERROR_SUCCESS) return 0;
    std::vector<DISPLAYCONFIG_PATH_INFO> paths(np);
    std::vector<DISPLAYCONFIG_MODE_INFO> modes(nm);
    if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, paths.data(), &nm, modes.data(),
            nullptr) != ERROR_SUCCESS)
        return 0;
    for (UINT32 i = 0; i < np; ++i) {
        DISPLAYCONFIG_SOURCE_DEVICE_NAME source{};
        source.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof(source),
            paths[i].sourceInfo.adapterId, paths[i].sourceInfo.id};
        if (DisplayConfigGetDeviceInfo(&source.header) != ERROR_SUCCESS) continue;
        if (wcscmp(source.viewGdiDeviceName, gdi_name) != 0) continue;
        DISPLAYCONFIG_SDR_WHITE_LEVEL white{};
        white.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, sizeof(white),
            paths[i].targetInfo.adapterId, paths[i].targetInfo.id};
        if (DisplayConfigGetDeviceInfo(&white.header) != ERROR_SUCCESS) return 0;
        return white.SDRWhiteLevel / 1000.f * 80.f;  // thousandths of scRGB's 80 nits
    }
    return 0;
}

// Choose the output containing the window, including on multi-GPU machines.
static com_ptr<IDXGIAdapter1> adapter_for(HMONITOR monitor, bool &hdr, DXGI_OUTPUT_DESC1 &out) {
    com_ptr<IDXGIFactory1> factory;
    check_hresult(CreateDXGIFactory1(guid_of<IDXGIFactory1>(), factory.put_void()));
    for (UINT i = 0;; ++i) {
        com_ptr<IDXGIAdapter1> adapter;
        auto hr = factory->EnumAdapters1(i, adapter.put());
        if (hr == DXGI_ERROR_NOT_FOUND) break;
        check_hresult(hr);
        for (UINT j = 0;; ++j) {
            com_ptr<IDXGIOutput> output;
            hr = adapter->EnumOutputs(j, output.put());
            if (hr == DXGI_ERROR_NOT_FOUND) break;
            check_hresult(hr);
            DXGI_OUTPUT_DESC1 desc{};
            check_hresult(output.as<IDXGIOutput6>()->GetDesc1(&desc));
            if (desc.Monitor == monitor) {
                hdr = desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                out = desc;
                return adapter;
            }
        }
    }
    throw std::runtime_error("Cannot determine output HDR mode");
}

static void capture(HWND hwnd) {
    if (!GraphicsCaptureSession::IsSupported()) throw std::runtime_error("WGC unavailable");
    auto monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    bool hdr = false;
    DXGI_OUTPUT_DESC1 output{};
    auto adapter = adapter_for(monitor, hdr, output);
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    check_hresult(D3D11CreateDevice(adapter.get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
        device.put(), nullptr, context.put()));
    com_ptr<::IInspectable> inspectable;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(
        device.as<IDXGIDevice>().get(), inspectable.put()));

    auto interop = get_activation_factory<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
    GraphicsCaptureItem item{nullptr};
    check_hresult(interop->CreateForWindow(hwnd, guid_of<GraphicsCaptureItem>(), put_abi(item)));
    auto pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        inspectable.as<Direct3D11::IDirect3DDevice>(), DirectXPixelFormat::R16G16B16A16Float,
        2, item.Size());
    auto session = pool.CreateCaptureSession(item);
    session.IsCursorCaptureEnabled(false);
    session.StartCapture();
    auto deadline = GetTickCount64() + 5000;
    auto frame = pool.TryGetNextFrame();
    while (!frame && GetTickCount64() < deadline) {
        Sleep(16);
        frame = pool.TryGetNextFrame();
    }
    if (!frame) throw std::runtime_error("No frame from WGC within 5s");
    auto access = frame.Surface().as<
        ::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
    com_ptr<ID3D11Texture2D> source;
    check_hresult(access->GetInterface(guid_of<ID3D11Texture2D>(), source.put_void()));
    D3D11_TEXTURE2D_DESC desc{};
    source->GetDesc(&desc);
    if (desc.Format != DXGI_FORMAT_R16G16B16A16_FLOAT ||
        desc.Width != frame.ContentSize().Width || desc.Height != frame.ContentSize().Height ||
        !desc.Height || !desc.Width || desc.Width > 48000000 / desc.Height)
        throw std::runtime_error("Unexpected or resized capture surface");
    desc.Usage = D3D11_USAGE_STAGING;
    desc.MiscFlags = desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    com_ptr<ID3D11Texture2D> staging;
    check_hresult(device->CreateTexture2D(&desc, nullptr, staging.put()));
    context->CopyResource(staging.get(), source.get());
    D3D11_MAPPED_SUBRESOURCE mapped{};
    check_hresult(context->Map(staging.get(), 0, D3D11_MAP_READ, 0, &mapped));
    frame.Close();
    session.Close();
    pool.Close();

    _setmode(_fileno(stdout), _O_BINARY);
    // Windows has no EDR multiplier. Report SDR white in scRGB units (0 with HDR off)
    // and the panel's peak over SDR white, the headroom Blaze rolls highlights toward
    // (0 if the peak is unknown or below SDR white).
    float white = 0, headroom = 0;
    if (hdr) {
        float sdr = sdr_white_nits(output.DeviceName);
        if (sdr <= 0) throw std::runtime_error("Cannot read the SDR white level");
        white = sdr / 80.f;
        if (output.MaxLuminance > sdr) headroom = output.MaxLuminance / sdr;
    }
    printf("BH1 %u %u %p %.4f %.4f\n", desc.Width, desc.Height, monitor, white, headroom);
    std::vector<float> row(desc.Width * 4);
    for (UINT y = 0; y < desc.Height; ++y) {
        auto p = static_cast<const BYTE *>(mapped.pData) + y * mapped.RowPitch;
        DirectX::PackedVector::XMConvertHalfToFloatStream(row.data(), sizeof(float),
            reinterpret_cast<const uint16_t *>(p), sizeof(uint16_t), row.size());
        if (fwrite(row.data(), sizeof(float), row.size(), stdout) != row.size())
            throw std::runtime_error("Cannot write frame");
    }
    context->Unmap(staging.get(), 0);
}

int main(int argc, char **argv) try {
    init_apartment(apartment_type::multi_threaded);
    Target target{argc > 1 ? strtoul(argv[1], nullptr, 10) : 0UL};
    if (target.pid) EnumWindows(consider, reinterpret_cast<LPARAM>(&target));
    if (!target.window) throw std::runtime_error("No visible window for PID");
    if (argc > 2 && strcmp(argv[2], "toggle") == 0) {
        auto key = 1L | (MapVirtualKeyW('P', MAPVK_VK_TO_VSC) << 16);
        if (!PostMessageW(target.window, WM_KEYDOWN, 'P', key) ||
            !PostMessageW(target.window, WM_KEYUP, 'P', key | 0xc0000000))
            throw std::runtime_error("Cannot send P to test window");
        return 0;
    }
    capture(target.window);
    return 0;
} catch (hresult_error const &e) {
    fprintf(stderr, "WGC error 0x%08x %s\n", e.code().value, to_string(e.message()).c_str());
    return 2;
} catch (const std::exception &e) {
    fprintf(stderr, "%s\n", e.what());
    return 2;
}

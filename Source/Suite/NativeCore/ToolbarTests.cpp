// Component tests: only windows and memory bitmaps created by this executable.
// No desktop capture, injected input, user windows or remote endpoint.
#include <windows.h>
#include <commctrl.h>
#include <cstdio>
#include <cstdlib>
#include <vector>
#include <string>
#include "FullScreenTitleBar.h"
static std::vector<UINT> messages;
static void Check(bool value,const char* message) {
    if(!value) { std::fprintf(stderr,"FAIL: %s\n",message);std::exit(1); }
}
static LRESULT CALLBACK Parent(HWND h,UINT m,WPARAM w,LPARAM l) {
    if(m>=tbWM_CLOSE&&m<=tbWM_CAD) { messages.push_back(m);return 0; }
    return DefWindowProcW(h,m,w,l);
}
static void Preview(const wchar_t* folder,int dpi,int width) {
    const auto layout=SuiteToolbar::Measure(dpi,width);
    Check(layout.width<=width,"toolbar exceeds monitor");
    RECT title=layout.Caption();Check(title.right>title.left,"title collides with buttons");
    for(int i=0;i<SuiteToolbar::ButtonCount;++i) {
        RECT r=layout.Button(i);
        Check(r.left>=0&&r.right<=layout.width&&r.top>=0&&r.bottom<=layout.height,"button outside toolbar");
        Check(r.right-r.left>=32&&r.bottom-r.top>=40,"button hit area too small");
        for(int j=0;j<i;++j) { RECT overlap{};auto q=layout.Button(j);Check(!IntersectRect(&overlap,&r,&q),"buttons overlap"); }
    }
    BITMAPINFO info{};info.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth=layout.width;info.bmiHeader.biHeight=-layout.height;
    info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;
    void* pixels=nullptr;HDC dc=CreateCompatibleDC(nullptr);
    HBITMAP bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&pixels,nullptr,0);
    Check(bitmap&&pixels,"create render target");HGDIOBJ old=SelectObject(dc,bitmap);
    HFONT font=CreateFontW(-MulDiv(10,layout.dpi,72),0,0,0,FW_MEDIUM,FALSE,FALSE,FALSE,
        DEFAULT_CHARSET,0,0,CLEARTYPE_QUALITY,0,L"Segoe UI");
    SuiteToolbar::Bar(dc,layout,L"辦公室工作站 · 192.168.1.25",font);
    for(int i=0;i<SuiteToolbar::ButtonCount;++i)SuiteToolbar::Button(dc,layout.Button(i),SuiteToolbar::Actions[i],
        SuiteToolbar::Actions[i]==tbIDC_CLOSE,false,true,true,false,true);
    GdiFlush();
    auto bytes=static_cast<unsigned char*>(pixels);
    for(int i=0;i<layout.width*layout.height;++i)bytes[i*4+3]=255;
    const unsigned size=layout.width*layout.height*4;
    BITMAPFILEHEADER file{};file.bfType=0x4d42;file.bfOffBits=sizeof(file)+sizeof(BITMAPINFOHEADER);file.bfSize=file.bfOffBits+size;
    std::wstring name=std::wstring(folder)+L"\\toolbar-"+std::to_wstring(dpi)+L"-"+std::to_wstring(width)+L".bmp";
    FILE* output=nullptr;_wfopen_s(&output,name.c_str(),L"wb");Check(output!=nullptr,"open preview");
    fwrite(&file,sizeof(file),1,output);fwrite(&info.bmiHeader,sizeof(info.bmiHeader),1,output);fwrite(pixels,size,1,output);fclose(output);
    SelectObject(dc,old);DeleteObject(font);DeleteObject(bitmap);DeleteDC(dc);
}
int wmain(int argc,wchar_t** argv) {
    Check(argc==2,"supply output directory");
    for(auto settings: {std::pair<int,int>{96,1920},{144,1920},{192,3840},{288,3840},{192,640},{144,1024}})
        Preview(argv[1],settings.first,settings.second);
    puts("PASS: 6 DPI/monitor layouts and shared vector renderer");
    INITCOMMONCONTROLSEX controls{sizeof(controls),ICC_STANDARD_CLASSES|ICC_WIN95_CLASSES};InitCommonControlsEx(&controls);
    WNDCLASSW wc{};wc.hInstance=GetModuleHandleW(nullptr);wc.lpfnWndProc=Parent;wc.lpszClassName=L"SuiteToolbarParentTest";
    RegisterClassW(&wc);HWND parent=CreateWindowW(wc.lpszClassName,L"Test",WS_OVERLAPPED,0,100,640,480,nullptr,nullptr,wc.hInstance,nullptr);
    Check(parent!=nullptr,"create private parent");
    DWORD before=0;
    for(int cycle=0;cycle<21;++cycle) {
        if(cycle==1)before=GetGuiResources(GetCurrentProcess(),GR_GDIOBJECTS);
        CTitleBar toolbar;toolbar.Create(wc.hInstance,parent,true,nullptr);
        HWND window=toolbar.GetSafeHwnd();Check(window!=nullptr,"toolbar creation");
        HRGN region=CreateRectRgn(0,0,0,0);Check(GetWindowRgn(window,region)==ERROR,"toolbar must be rectangular");DeleteObject(region);
        for(int action:SuiteToolbar::Actions) {
            HWND button=GetDlgItem(window,action);Check(button!=nullptr,"missing action button");
            Check((GetWindowLongPtrW(button,GWL_STYLE)&BS_TYPEMASK)==BS_OWNERDRAW,"action is not a real owner-drawn button");
        }
        messages.clear();
        for(int action: {tbIDC_PHOTO,tbIDC_MINIMIZE,tbIDC_MAXIMIZE,tbIDC_SWITCHMONITOR,tbIDC_CHAT,tbIDC_FT,tbIDC_CAD,tbIDC_CLOSE})
            SendMessageW(GetDlgItem(window,action),BM_CLICK,0,0);
        const std::vector<UINT> expected={tbWM_PHOTO,tbWM_MINIMIZE,tbWM_MAXIMIZE,tbWM_SWITCHMONITOR,tbWM_CHAT,tbWM_FT,tbWM_CAD,tbWM_CLOSE};
        Check(messages==expected,"action routing changed");
        SendMessageW(GetDlgItem(window,tbIDC_SCREEN),BM_CLICK,0,0);Check(messages.back()==tbWM_FITSCREEN,"fit command");
        SendMessageW(GetDlgItem(window,tbIDC_SCREEN),BM_CLICK,0,0);Check(messages.back()==tbWM_NOSCALE,"original-size command");
        SendMessageW(GetDlgItem(window,tbIDC_PIN),BM_CLICK,0,0);
        wchar_t text[32]{};GetWindowTextW(GetDlgItem(window,tbIDC_PIN),text,32);Check(std::wstring(text)==L"取消固定","pin state");
        SendMessageW(GetDlgItem(window,tbIDC_PIN),BM_CLICK,0,0);
        SendMessageW(window,WM_COMMAND,tbWMCOMMANDIDStart,0);Check(messages.back()==tbWM_MAXIMIZE,"legacy menu restore route");
        SendMessageW(window,WM_DPICHANGED,MAKEWPARAM(192,192),0);
        RECT r{};GetWindowRect(GetDlgItem(window,tbIDC_PIN),&r);Check(r.bottom-r.top>=60,"DPI resize");
    }
    DestroyWindow(parent);GdiFlush();
    DWORD after=GetGuiResources(GetCurrentProcess(),GR_GDIOBJECTS);
    std::printf("GDI resources after warmup/final: %lu / %lu\n",before,after);
    Check(after<=before+3,"GDI resources leaked across creation/DPI/destruction");
    puts("PASS: real control IDs, parent commands, pin/scale state, DPI and 20 lifecycle iterations");
    return 0;
}

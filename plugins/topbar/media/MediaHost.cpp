#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A000006
#include <windows.h>
#include <roapi.h>
#include <shellapi.h>
#include <shobjidl.h>
#include "MediaCompatibility.h"
extern "C" void* memset(void* dst,int val,size_t n){
    auto p=(volatile BYTE*)dst;
    while(n--)*p++=(BYTE)val;
    return dst;
}
void report(const char*,HRESULT){}
#include "MediaServices.h"

// Only serve the paired standalone taskbar and desktop in this directory.
HANDLE owner(DWORD pid, bool shell){
    HANDLE p=OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
    if(!p)return nullptr;
    WCHAR path[768],own[768];DWORD n=ARRAYSIZE(path);
    DWORD len=GetModuleFileNameW(nullptr,own,ARRAYSIZE(own));
    if(len&&len<ARRAYSIZE(own)&&QueryFullProcessImageNameW(p,0,path,&n)){
        while(len&&own[len-1]!=L'\\')--len;
        if(len&&n>len&&CompareStringOrdinal(own,len,path,len,TRUE)==CSTR_EQUAL){
            if(!lstrcmpiW(path+len,L"topbar.exe")||(shell&&!lstrcmpiW(path+len,L"rust-explorer.exe")))return p;
        }
    }
    CloseHandle(p);return nullptr;
}
HRESULT factoryStatus(){
    IClassFactory* factory=nullptr;
    auto hr=CoGetClassObject(manager,CLSCTX_LOCAL_SERVER,nullptr,IID_PPV_ARGS(&factory));
    if(SUCCEEDED(hr)&&!factory)return E_POINTER;
    if(factory)factory->Release();
    return hr;
}
bool unavailable(){return factoryStatus()==REGDB_E_CLASSNOTREG;}
struct MediaApi {
    HRESULT (WINAPI* start)()=nullptr;
    void (WINAPI* stop)()=nullptr;
    bool resolve(){
        // Resolve both before publishing anything. Keep this system module
        // loaded for the lifetime of the isolated host.
        auto mod=LoadLibraryExW(L"NPSM.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        if(!mod)return false;
        start=(decltype(start))GetProcAddress(mod,"RegisterNowPlayingSessionManagerFactory");
        stop=(decltype(stop))GetProcAddress(mod,"UnregisterNowPlayingSessionManagerFactory");
        return start&&stop;
    }
};
HANDLE parents[2],halt;
DWORD WINAPI guard(void*){
    if(WaitForMultipleObjects(2,parents,FALSE,INFINITE)!=WAIT_FAILED){
        SetEvent(halt);
        Sleep(3000);ExitProcess(40);
    }
    return 0;
}
int serve(HWND shell,bool trial,DWORD pid,mediaCompat::Files& files,const MediaApi& api){
    GUID id;WCHAR name[72];lstrcpyW(name,L"WinRustViews");
    if(FAILED(CoCreateGuid(&id))||!StringFromGUID2(id,name+12,60))return 10;
    auto desktop=CreateDesktopW(name,nullptr,nullptr,0,DESKTOP_CREATEWINDOW|DESKTOP_READOBJECTS|DESKTOP_WRITEOBJECTS,nullptr);
    if(!desktop)return 11;
    viewLab::ready=CreateEventW(nullptr,TRUE,FALSE,nullptr);
    viewLab::finished=CreateEventW(nullptr,TRUE,FALSE,nullptr);
    if(!viewLab::ready||!viewLab::finished)return 12;
    auto thread=CreateThread(nullptr,0,viewLab::worker,desktop,0,nullptr);
    if(!thread)return 13;
    HANDLE events[]={thread,halt,viewLab::ready};
    int result=14;
    if(WaitForMultipleObjects(3,events,FALSE,3000)==WAIT_OBJECT_0+2&&
       GetShellWindow()==shell&&checkViews()==S_OK&&unavailable()){
        result=15;
        if(SUCCEEDED(api.start())){
            files.release();
            result=factoryStatus()==S_OK&&GetShellWindow()==shell?0:17;
            WCHAR signal[64];wsprintfW(signal,L"Local\\WinRust.MediaReady.%u",pid);
            auto event=result?nullptr:OpenEventW(EVENT_MODIFY_STATE,FALSE,signal);
            if(event){SetEvent(event);CloseHandle(event);}
            // Keep the broker alive with the standalone shell: players publish on playback,
            // not necessarily when a new controller connects minutes later.
            auto deadline=GetTickCount64()+14000;
            while(!result&&GetShellWindow()==shell){
                auto now=GetTickCount64();
                if(!deadline||(trial&&now>=deadline))break;
                if(MsgWaitForMultipleObjects(2,events,FALSE,trial?(DWORD)(deadline-now):INFINITE,QS_ALLINPUT)!=WAIT_OBJECT_0+2)break;
                MSG msg;
                while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){
                    if(msg.message==WM_QUIT){deadline=0;break;}
                    TranslateMessage(&msg);DispatchMessageW(&msg);
                }
            }
            api.stop();
        }
    }
    SetEvent(viewLab::finished);
    DWORD code=0;
    if(WaitForSingleObject(thread,2500)!=WAIT_OBJECT_0||!GetExitCodeThread(thread,&code)||code)return 16;
    CloseHandle(thread);CloseDesktop(desktop);
    return result;
}
extern "C" void mediaHost(){
    SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOGPFAULTERRORBOX);
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    int argc=0;auto args=CommandLineToArgvW(GetCommandLineW(),&argc);
    if(args&&argc==2&&!lstrcmpW(args[1],L"--policy-test"))ExitProcess(mediaCompat::policyTest()?0:62);
    if(args&&argc==2&&!lstrcmpW(args[1],L"--check-system")){
        mediaCompat::Files check;
        auto result=check.check();
        MediaApi api;
        if(!result&&!api.resolve())result=63;
        check.release();
        ExitProcess(result);
    }
    if(!args||argc!=3)ExitProcess(1);
    bool trial=!lstrcmpW(args[1],L"--trial");
    if(!trial&&lstrcmpW(args[1],L"--owner"))ExitProcess(1);
    DWORD pid=0,session=0,desktopPid=0;
    for(auto s=args[2];*s;s++){
        if(*s<L'0'||*s>L'9'||pid>429496728)ExitProcess(1);
        pid=pid*10+*s-L'0';
    }
    LocalFree(args);
    auto shell=GetShellWindow();
    if(!pid||!shell||!GetWindowThreadProcessId(shell,&desktopPid)||
       !ProcessIdToSessionId(pid,&session)||session!=WTSGetActiveConsoleSessionId()||
       !session||GetSystemMetrics(SM_REMOTESESSION)||!ProcessIdToSessionId(GetCurrentProcessId(),&session)||
       session!=WTSGetActiveConsoleSessionId())ExitProcess(2);
    parents[0]=owner(pid,false);parents[1]=owner(desktopPid,true);
    if(!parents[0]||!parents[1])ExitProcess(3);
    halt=CreateEventW(nullptr,TRUE,FALSE,nullptr);
    if(!halt||!CreateThread(nullptr,0,guard,nullptr,0,nullptr))ExitProcess(4);
    if(!CreateMutexW(nullptr,TRUE,L"Local\\WinRust.MediaHost.v1")||GetLastError()==ERROR_ALREADY_EXISTS)ExitProcess(5);
    mediaCompat::Files files;
    if(int reason=files.check())ExitProcess(reason);
    if(FAILED(RoInitialize(RO_INIT_SINGLETHREADED)))ExitProcess(7);
    MediaApi api;
    if(!api.resolve())ExitProcess(63);
    int result=unavailable()&&checkViews()==REGDB_E_CLASSNOTREG?serve(shell,trial,pid,files,api):8;
    RoUninitialize();
    ExitProcess(result);
}

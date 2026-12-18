// Private Windows 10 ABI. Only used in a disposable, build-gated helper or lab.
// The OS owns the controller implementation. No desktop UI components.
namespace viewLab {
bool hold=false;
HANDLE ready,finished;
constexpr GUID controllerClass={0x23650f94,0x13b8,0x4f39,{0xb2,0xc3,0x81,0x7e,0x65,0x64,0xa7,0x56}};
constexpr GUID controllerInterface={0xd6948331,0xeaf5,0x4365,{0x86,0xac,0xd8,0xd1,0xd0,0x3b,0x46,0x00}};
struct Controller: IUnknown {
    virtual HRESULT STDMETHODCALLTYPE Start()=0;
    virtual HRESULT STDMETHODCALLTYPE Stop()=0;
    virtual HRESULT STDMETHODCALLTYPE SetCreationBehavior(IUnknown*)=0;
};
struct Creator: IUnknown {
    virtual HRESULT STDMETHODCALLTYPE component(REFCLSID,REFIID,void**)=0;
};
constexpr GUID pc={0x1e35b0d0,0x49f2,0x4acb,{0xa9,0xa5,0x4d,0x2d,0xa8,0x33,0x1b,0x02}};
constexpr GUID creatorId={0x329e4902,0xae76,0x4a2c,{0xa5,0x57,0xe9,0xc4,0xaa,0x2a,0xb9,0xd8}};
constexpr GUID appViews={0xfddb1402,0x6a7d,0x4044,{0xb8,0x5b,0x3a,0xc4,0x49,0x82,0x4b,0xe8}};
struct ViewPolicy: IUnknown {
    static constexpr GUID behaviorId={0xac46f07f,0x3544,0x48d9,{0xb2,0xd3,0xf5,0x7b,0x38,0x8a,0xe3,0x61}};
    LONG refs=1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid,void** out)override{
        if(!out)return E_POINTER;
        *out=nullptr;
        if(!InlineIsEqualGUID(iid,behaviorId)&&!InlineIsEqualGUID(iid,__uuidof(IUnknown))&&!InlineIsEqualGUID(iid,__uuidof(IAgileObject))){
            WCHAR name[48];char msg[50];
            if(StringFromGUID2(iid,name,48)&&WideCharToMultiByte(CP_UTF8,0,name,-1,msg,50,nullptr,nullptr))
                report(msg,E_NOINTERFACE);
            return E_NOINTERFACE;
        }
        *out=this;AddRef();return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef()override{return InterlockedIncrement(&refs);}
    ULONG STDMETHODCALLTYPE Release()override{return InterlockedDecrement(&refs);}
    virtual HRESULT STDMETHODCALLTYPE begin(){report("controller thread",S_OK);return S_OK;}
    IProfferService* services=nullptr;
    DWORD ticket=0;
    virtual HRESULT STDMETHODCALLTYPE end(){
        if(services){
            if(ticket)report("revoke",services->RevokeService(ticket));
            services->Release();services=nullptr;
        }
        report("thread ended",S_OK);return S_OK;
    }
    virtual HRESULT STDMETHODCALLTYPE created(IUnknown* shell){
        if(!shell)return E_POINTER;
        auto hr=shell->QueryInterface(IID_PPV_ARGS(&services));
        report("service collection",hr);
        if(FAILED(hr)||!services)return FAILED(hr)?hr:E_POINTER;
        IServiceProvider* component=nullptr;
        hr=create(0,IID_PPV_ARGS(&component));
        if(SUCCEEDED(hr)&&component){
            IUnknown* test=nullptr;
            hr=component->QueryService(views,views,(void**)&test);
            report("direct views",hr);
            if(SUCCEEDED(hr)&&test){
                test->Release();
                hr=services->ProfferService(views,component,&ticket);
                report("publish system views",hr);
            }
            component->Release();
        }
        return S_OK;
    }
    virtual HRESULT STDMETHODCALLTYPE count(UINT* n){if(!n)return E_POINTER;*n=0;return S_OK;}
    virtual HRESULT STDMETHODCALLTYPE create(UINT i,REFIID iid,void** out){
        if(!out)return E_POINTER;
        *out=nullptr;
        if(i)return E_INVALIDARG;
        Creator* factory=nullptr;
        auto hr=CoCreateInstance(pc,nullptr,CLSCTX_INPROC_SERVER,creatorId,(void**)&factory);
        report("pc factory",hr);
        if(SUCCEEDED(hr)&&factory){
            hr=factory->component(appViews,iid,out);
            report("views",hr);
            factory->Release();
        }
        return hr;
    }
    virtual HRESULT STDMETHODCALLTYPE should(UINT i,BOOL* yes,GUID* id){
        if(!yes||!id)return E_POINTER;
        *yes=FALSE;*id=GUID{};return S_OK;
    }
    virtual HRESULT STDMETHODCALLTYPE monitors(BOOL,UINT* n){if(!n)return E_POINTER;*n=0;return S_OK;}
    virtual HRESULT STDMETHODCALLTYPE monitor(BOOL,UINT,REFIID,void** out){if(out)*out=nullptr;return E_NOTIMPL;}
};
void pump(DWORD ms,HANDLE stop=nullptr){
    auto deadline=GetTickCount64()+ms;
    for(;;){
        MSG msg;
        while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){
            if(msg.message==WM_QUIT)return;
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        auto now=GetTickCount64();
        if(now>=deadline)return;
        auto rc=MsgWaitForMultipleObjects(stop?1:0,stop?&stop:nullptr,FALSE,(DWORD)(deadline-now),QS_ALLINPUT);
        if(rc==WAIT_FAILED||(stop&&rc==WAIT_OBJECT_0))return;
    }
}
DWORD WINAPI worker(void* param){
    HDESK desktop=(HDESK)param;
    if(!SetThreadDesktop(desktop)||GetThreadDesktop(GetCurrentThreadId())!=desktop||
       GetShellWindow()||FindWindowW(L"Shell_TrayWnd",nullptr))return 21;
    if(FAILED(RoInitialize(RO_INIT_SINGLETHREADED)))return 22;
    if(checkViews()!=REGDB_E_CLASSNOTREG)return 23;
    auto w=CreateWindowExW(WS_EX_TOOLWINDOW,L"STATIC",L"WinRust Media Lab",WS_POPUP,
        0,0,300,160,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);
    using RegisterDesktop=BOOL(WINAPI*)(HWND);
    auto bind=(RegisterDesktop)GetProcAddress(GetModuleHandleW(L"user32.dll"),"SetShellWindow");
    if(!w||!bind||GetShellWindow()||!bind(w)||GetShellWindow()!=w)return 24;
    Controller* ctl=nullptr;
    auto hr=CoCreateInstance(controllerClass,nullptr,CLSCTX_INPROC_SERVER,controllerInterface,(void**)&ctl);
    report("controller",hr);
    if(FAILED(hr)||!ctl)return 25;
    static ViewPolicy behavior;
    hr=ctl->SetCreationBehavior(&behavior);
    report("views policy",hr);
    if(SUCCEEDED(hr)&&GetShellWindow()==w){
        hr=ctl->Start();
        report("start",hr);
        if(SUCCEEDED(hr)){
            pump(ready?10:600);
            hr=checkViews();
            if(ready){
                if(hr==S_OK){SetEvent(ready);pump(INFINITE,finished);}
            }else if(hold&&hr==S_OK)pump(10200);
            auto stopped=ctl->Stop();
            report("stop",stopped);
            if(FAILED(stopped))hr=stopped;
        }
    }
    ctl->Release();
    pump(150);
    DestroyWindow(w);
    RoUninitialize();
    return FAILED(hr)?26:0;
}
}
